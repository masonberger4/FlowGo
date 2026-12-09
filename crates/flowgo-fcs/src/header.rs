//! The fixed-size HEADER segment.

use std::fmt;

use crate::error::FcsError;

/// Number of bytes in a full HEADER: version, padding and six offsets.
pub(crate) const HEADER_LEN: usize = 58;
/// A HEADER must at least hold the version and the TEXT offsets.
pub(crate) const HEADER_MIN: usize = 26;

/// FCS version from the first six bytes of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    /// Major version, 2 or 3.
    pub major: u8,
    /// Minor version.
    pub minor: u8,
}

impl Version {
    /// FCS 2.0.
    pub const V2_0: Version = Version { major: 2, minor: 0 };
    /// FCS 3.0.
    pub const V3_0: Version = Version { major: 3, minor: 0 };
    /// FCS 3.1.
    pub const V3_1: Version = Version { major: 3, minor: 1 };
    /// FCS 3.2.
    pub const V3_2: Version = Version { major: 3, minor: 2 };
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FCS{}.{}", self.major, self.minor)
    }
}

/// A byte range inside the file, with an inclusive end as FCS writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Segment {
    /// Offset of the first byte.
    pub begin: u64,
    /// Offset of the last byte.
    pub end: u64,
}

impl Segment {
    /// True when the segment is absent (both offsets zero) or inverted.
    pub fn is_empty(&self) -> bool {
        (self.begin == 0 && self.end == 0) || self.end < self.begin
    }

    /// Length in bytes, zero for an empty segment.
    pub fn len(&self) -> u64 {
        if self.is_empty() {
            0
        } else {
            (self.end - self.begin).saturating_add(1)
        }
    }
}

/// The parsed HEADER segment. Offsets are relative to the start of the data set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// Declared FCS version.
    pub version: Version,
    /// Primary TEXT segment.
    pub text: Segment,
    /// DATA segment, zero when the offsets live only in TEXT.
    pub data: Segment,
    /// ANALYSIS segment, usually absent.
    pub analysis: Segment,
}

/// Parses a HEADER from the first bytes of a data set.
///
/// `bytes` may be shorter than [`HEADER_LEN`] for tiny files; missing offset
/// fields then read as zero.
pub(crate) fn parse_header(bytes: &[u8]) -> Result<Header, FcsError> {
    if bytes.len() < 6 || !bytes[..3].eq_ignore_ascii_case(b"FCS") {
        return Err(FcsError::NotFcs);
    }
    let version = parse_version(&bytes[..6])?;
    if bytes.len() < HEADER_MIN {
        return Err(FcsError::BadHeader(format!(
            "header is {} bytes, need at least {HEADER_MIN}",
            bytes.len()
        )));
    }
    let field = |index: usize| -> Result<u64, FcsError> {
        let start = 10 + index * 8;
        let raw = bytes.get(start..start + 8).unwrap_or(&[]);
        parse_offset(raw, index)
    };
    Ok(Header {
        version,
        text: Segment {
            begin: field(0)?,
            end: field(1)?,
        },
        data: Segment {
            begin: field(2)?,
            end: field(3)?,
        },
        // Writers often leave the ANALYSIS fields blank or fill them with
        // junk, and nothing depends on them, so they never fail the parse.
        analysis: Segment {
            begin: field(4).unwrap_or(0),
            end: field(5).unwrap_or(0),
        },
    })
}

fn parse_version(bytes: &[u8]) -> Result<Version, FcsError> {
    let shown = || String::from_utf8_lossy(bytes).into_owned();
    let (major, dot, minor) = (bytes[3], bytes[4], bytes[5]);
    if dot != b'.' || !major.is_ascii_digit() || !minor.is_ascii_digit() {
        return Err(FcsError::UnsupportedVersion(shown()));
    }
    let version = Version {
        major: major - b'0',
        minor: minor - b'0',
    };
    if version.major != 2 && version.major != 3 {
        return Err(FcsError::UnsupportedVersion(shown()));
    }
    Ok(version)
}

/// Parses one 8-byte ASCII offset field. Blank fields mean zero.
fn parse_offset(raw: &[u8], index: usize) -> Result<u64, FcsError> {
    let mut value: u64 = 0;
    let mut seen_digit = false;
    for &b in raw {
        match b {
            b'0'..=b'9' => {
                seen_digit = true;
                value = value * 10 + u64::from(b - b'0');
            }
            b' ' | 0 | b'\t' => {}
            _ => {
                return Err(FcsError::BadHeader(format!(
                    "offset field {index} holds {:?}",
                    String::from_utf8_lossy(raw)
                )));
            }
        }
    }
    let _ = seen_digit;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(version: &str, offsets: [&str; 6]) -> Vec<u8> {
        let mut out = format!("{version}    ").into_bytes();
        for o in offsets {
            out.extend_from_slice(format!("{o:>8}").as_bytes());
        }
        out
    }

    #[test]
    fn parses_standard_header() {
        let h = parse_header(&header("FCS3.1", ["58", "2066", "2067", "412755", "0", "0"]));
        let h = h.expect("valid header");
        assert_eq!(h.version, Version::V3_1);
        assert_eq!(h.text, Segment { begin: 58, end: 2066 });
        assert_eq!(h.data.len(), 412755 - 2067 + 1);
        assert!(h.analysis.is_empty());
    }

    #[test]
    fn blank_and_junk_analysis_fields_are_zero() {
        let h = parse_header(&header("FCS2.0", ["256", "1000", "1024", "2000", "", "abc"]));
        assert!(h.expect("valid header").analysis.is_empty());
    }

    #[test]
    fn rejects_other_files() {
        assert!(matches!(
            parse_header(b"PK\x03\x04 not fcs at all........."),
            Err(FcsError::NotFcs)
        ));
        assert!(matches!(
            parse_header(&header("FCS4.0", ["58", "100", "0", "0", "0", "0"])),
            Err(FcsError::UnsupportedVersion(_))
        ));
        assert!(matches!(
            parse_header(&header("FCS3.0", ["58", "1x0", "0", "0", "0", "0"])),
            Err(FcsError::BadHeader(_))
        ));
        assert!(matches!(parse_header(b"FCS3.0    "), Err(FcsError::BadHeader(_))));
    }

    #[test]
    fn display_matches_file_signature() {
        assert_eq!(Version::V3_2.to_string(), "FCS3.2");
    }
}
