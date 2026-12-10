//! Writer for FCS 3.1 list-mode files of 32-bit floats.
//!
//! [`FcsWriter`] writes the HEADER and TEXT segments when it is made, then
//! takes events one at a time, so a file of any size is written in the
//! memory of one event. The number of events must be known at the start,
//! because the TEXT segment names where the DATA segment ends.
//!
//! The file follows FCS 3.1: little-endian `$DATATYPE` F, `$MODE` L, every
//! required keyword, and the DATA offsets in both HEADER and TEXT, with the
//! HEADER's set to zero when they pass 99,999,999 bytes as the standard
//! says. It ends with the optional CRC field written as `00000000`.
//!
//! # Example
//!
//! ```
//! use flowgo_fcs::write::{FcsWriter, WriteParameter};
//!
//! # fn main() -> std::io::Result<()> {
//! let parameters = [WriteParameter::new("FSC-A", 262_144.0), WriteParameter::new("SSC-A", 262_144.0)];
//! let mut writer = FcsWriter::new(Vec::new(), &parameters, 2, &[("$CYT".into(), "Example".into())])?;
//! writer.write_event(&[1000.0, 2000.0])?;
//! writer.write_event(&[1500.0, 2500.0])?;
//! let bytes = writer.finish()?;
//! assert!(bytes.starts_with(b"FCS3.1"));
//! # Ok(())
//! # }
//! ```

use std::fmt::Write as _;
use std::io::{self, Write};

/// One parameter of a file to write.
#[derive(Clone, Debug, PartialEq)]
pub struct WriteParameter {
    /// `$PnN`, the short name, such as "FSC-A".
    pub name: String,
    /// `$PnS`, what it measures, such as "CD3 PE", when there is a label.
    pub label: Option<String>,
    /// `$PnR`, the range. It is written rounded up to a whole number.
    pub range: f64,
}

impl WriteParameter {
    /// A parameter with no label.
    pub fn new(name: impl Into<String>, range: f64) -> WriteParameter {
        WriteParameter {
            name: name.into(),
            label: None,
            range,
        }
    }
}

/// Keywords the writer sets itself. Any of these among the keywords passed
/// in is left out, as is every `$Pn` keyword, because they describe the file
/// being written and not the one the keywords came from.
const OWN: &[&str] = &[
    "$BEGINANALYSIS",
    "$ENDANALYSIS",
    "$BEGINSTEXT",
    "$ENDSTEXT",
    "$BEGINDATA",
    "$ENDDATA",
    "$BYTEORD",
    "$DATATYPE",
    "$MODE",
    "$NEXTDATA",
    "$PAR",
    "$TOT",
];

/// True for a keyword the writer sets itself, so one passed in is dropped:
/// the segment offsets and data format, `$PAR`, `$TOT` and `$Pn...`.
pub fn is_structural(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    if OWN.contains(&upper.as_str()) {
        return true;
    }
    // $P followed by a number: $P1N, $P12DISPLAY, ...
    upper
        .strip_prefix("$P")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

const DELIMITER: char = '/';
const HEADER_BYTES: u64 = 58;
/// The largest offset the HEADER's eight-character fields can hold.
const HEADER_MAX: u64 = 99_999_999;

/// Writes an FCS 3.1 file of 32-bit float events.
#[derive(Debug)]
pub struct FcsWriter<W: Write> {
    out: W,
    parameters: usize,
    events: u64,
    written: u64,
    row: Vec<u8>,
}

impl<W: Write> FcsWriter<W> {
    /// Writes the HEADER and TEXT for `events` events of `parameters`, and
    /// returns the writer, ready for the events.
    ///
    /// `keywords` are copied into TEXT after the writer's own, in order,
    /// except those [`is_structural`] names and any with an empty name.
    /// A value that is empty is written as one space, since FCS has no way
    /// to store an empty value.
    pub fn new(
        mut out: W,
        parameters: &[WriteParameter],
        events: u64,
        keywords: &[(String, String)],
    ) -> io::Result<FcsWriter<W>> {
        if parameters.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "an FCS file needs a parameter",
            ));
        }
        let data_bytes = events
            .checked_mul(parameters.len() as u64 * 4)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "too many events"))?;

        let mut tail = String::new();
        let _ = write!(tail, "/$BYTEORD/1,2,3,4/$DATATYPE/F/$MODE/L/$NEXTDATA/0");
        let _ = write!(tail, "/$PAR/{}/$TOT/{}", parameters.len(), events);
        for (at, parameter) in parameters.iter().enumerate() {
            let n = at + 1;
            push(&mut tail, &format!("$P{n}N"), &parameter.name);
            if let Some(label) = parameter.label.as_deref().filter(|label| !label.is_empty()) {
                push(&mut tail, &format!("$P{n}S"), label);
            }
            let range = if parameter.range.is_finite() && parameter.range >= 1.0 {
                parameter.range.ceil()
            } else {
                1.0
            };
            let _ = write!(tail, "/$P{n}B/32/$P{n}E/0,0/$P{n}R/{range}");
        }
        for (key, value) in keywords {
            if !key.is_empty() && !is_structural(key) {
                push(&mut tail, key, value);
            }
        }
        tail.push(DELIMITER);

        // The offsets are written in TEXT, so its length depends on them.
        // Two passes settle it: the second can only differ from the first
        // when a number gains a digit, and a third would then match.
        let mut text_end = HEADER_BYTES + tail.len() as u64 + 80;
        let mut text = String::new();
        for _ in 0..4 {
            let data_start = text_end + 1;
            let data_end = if data_bytes == 0 {
                data_start
            } else {
                data_start + data_bytes - 1
            };
            text = format!(
                "/$BEGINANALYSIS/0/$ENDANALYSIS/0/$BEGINSTEXT/0/$ENDSTEXT/0/$BEGINDATA/{data_start}/$ENDDATA/{data_end}{tail}"
            );
            let end = HEADER_BYTES + text.len() as u64 - 1;
            if end == text_end {
                break;
            }
            text_end = end;
        }
        let data_start = text_end + 1;
        let data_end = if data_bytes == 0 {
            data_start
        } else {
            data_start + data_bytes - 1
        };
        let (header_start, header_end) = if data_end > HEADER_MAX {
            (0, 0)
        } else {
            (data_start, data_end)
        };
        let header = format!(
            "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
            HEADER_BYTES, text_end, header_start, header_end, 0, 0
        );
        debug_assert_eq!(header.len() as u64, HEADER_BYTES);
        out.write_all(header.as_bytes())?;
        out.write_all(text.as_bytes())?;
        Ok(FcsWriter {
            out,
            parameters: parameters.len(),
            events,
            written: 0,
            row: Vec::with_capacity(parameters.len() * 4),
        })
    }

    /// Writes one event: a value for each parameter, in order.
    pub fn write_event(&mut self, values: &[f32]) -> io::Result<()> {
        if values.len() != self.parameters {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("an event needs {} values, not {}", self.parameters, values.len()),
            ));
        }
        if self.written == self.events {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "more events than the file was made for",
            ));
        }
        self.row.clear();
        for value in values {
            self.row.extend_from_slice(&value.to_le_bytes());
        }
        self.out.write_all(&self.row)?;
        self.written += 1;
        Ok(())
    }

    /// Events written so far.
    pub fn written(&self) -> u64 {
        self.written
    }

    /// Ends the file and gives back the output. It fails when fewer events
    /// were written than the file was made for.
    pub fn finish(mut self) -> io::Result<W> {
        if self.written != self.events {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} of {} events were written", self.written, self.events),
            ));
        }
        self.out.write_all(b"00000000")?;
        self.out.flush()?;
        Ok(self.out)
    }
}

/// Appends `/key/value` with delimiters in either doubled.
fn push(text: &mut String, key: &str, value: &str) {
    text.push(DELIMITER);
    escape(text, key);
    text.push(DELIMITER);
    if value.is_empty() {
        text.push(' ');
    } else {
        escape(text, value);
    }
}

fn escape(text: &mut String, value: &str) {
    for c in value.chars() {
        text.push(c);
        if c == DELIMITER {
            text.push(DELIMITER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structural_keywords_are_known() {
        assert!(is_structural("$P1N"));
        assert!(is_structural("$p12display"));
        assert!(is_structural("$TOT"));
        assert!(is_structural("$BeginData"));
        assert!(!is_structural("$PLATEID"));
        assert!(!is_structural("$CYT"));
        assert!(!is_structural("WELL ID"));
    }

    #[test]
    fn delimiters_are_doubled() {
        let mut text = String::new();
        push(&mut text, "A/B", "");
        push(&mut text, "C", "x/y");
        assert_eq!(text, "/A//B/ /C/x//y");
    }

    #[test]
    fn counts_must_match() {
        let parameters = [WriteParameter::new("A", 10.0)];
        let mut writer = FcsWriter::new(Vec::new(), &parameters, 1, &[]).unwrap();
        assert!(writer.write_event(&[1.0, 2.0]).is_err());
        writer.write_event(&[1.0]).unwrap();
        assert!(writer.write_event(&[1.0]).is_err());
        assert!(writer.finish().is_ok());
        let writer = FcsWriter::new(Vec::new(), &parameters, 2, &[]).unwrap();
        assert!(writer.finish().is_err());
    }
}
