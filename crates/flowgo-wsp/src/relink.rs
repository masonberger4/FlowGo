//! Finding a workspace's FCS files again. See the crate documentation.

use flowgo_fcs::{FcsError, FcsFile, ReadAt};

use crate::model::Sample;

/// What identifies an FCS file, on the workspace side or on the disk side.
/// A field is `None` when the keyword is absent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileIdentity {
    /// The file's name on disk, without folders. A weak hint only: it
    /// breaks ties and never rules a file out.
    pub file_name: Option<String>,
    /// `$FIL`, the name the cytometer gave the file.
    pub fil: Option<String>,
    /// `$TOT`, the number of events.
    pub events: Option<u64>,
    /// `$DATE`.
    pub date: Option<String>,
    /// `$BTIM`, when acquisition started.
    pub start_time: Option<String>,
    /// `$ETIM`, when acquisition ended.
    pub end_time: Option<String>,
    /// `$CYT`, the cytometer.
    pub cytometer: Option<String>,
    /// `$PLATEID`, or `PLATE ID` on older BD instruments.
    pub plate: Option<String>,
    /// `$PLATENAME`, or `PLATE NAME`.
    pub plate_name: Option<String>,
    /// `$WELLID`, or `WELL ID`.
    pub well: Option<String>,
}

impl FileIdentity {
    /// The identity of an open FCS file. `file_name` is its name on disk,
    /// when it has one.
    pub fn of_fcs<S: ReadAt>(file: &FcsFile<S>, file_name: Option<&str>) -> Result<FileIdentity, FcsError> {
        let keyword = |names: &[&str]| -> Result<Option<String>, FcsError> {
            for name in names {
                if let Some(value) = file.keyword(name)? {
                    let value = value.trim();
                    if !value.is_empty() {
                        return Ok(Some(value.to_owned()));
                    }
                }
            }
            Ok(None)
        };
        Ok(FileIdentity {
            file_name: file_name.map(str::to_owned),
            fil: keyword(&["$FIL"])?,
            events: Some(file.event_count()),
            date: keyword(&["$DATE"])?,
            start_time: keyword(&["$BTIM"])?,
            end_time: keyword(&["$ETIM"])?,
            cytometer: keyword(&["$CYT"])?,
            plate: keyword(&["$PLATEID", "PLATE ID"])?,
            plate_name: keyword(&["$PLATENAME", "PLATE NAME"])?,
            well: keyword(&["$WELLID", "WELL ID"])?,
        })
    }

    /// How well `file` fits this identity: `None` when a keyword both sides
    /// have differs, or when too little agrees to call it a match;
    /// otherwise a score, higher for more agreement.
    pub fn score(&self, file: &FileIdentity) -> Option<u32> {
        fn same<T: ?Sized>(a: Option<&T>, b: Option<&T>, equal: impl Fn(&T, &T) -> bool) -> Option<bool> {
            Some(equal(a?, b?))
        }
        let text = |a: &Option<String>, b: &Option<String>| same(a.as_deref(), b.as_deref(), |a, b| a == b);
        let loose = |a: &Option<String>, b: &Option<String>| {
            same(a.as_deref(), b.as_deref(), |a: &str, b: &str| {
                a.eq_ignore_ascii_case(b)
            })
        };
        // (agreement, weight, names the file by itself)
        let checks = [
            (text(&self.fil, &file.fil), 6, true),
            (
                same(self.events.as_ref(), file.events.as_ref(), |a, b| a == b),
                4,
                false,
            ),
            (text(&self.start_time, &file.start_time), 4, true),
            (text(&self.end_time, &file.end_time), 2, false),
            (loose(&self.date, &file.date), 2, false),
            (loose(&self.cytometer, &file.cytometer), 2, false),
            (text(&self.plate, &file.plate), 2, false),
            (text(&self.plate_name, &file.plate_name), 2, false),
            (
                same(self.well.as_deref(), file.well.as_deref(), |a, b| {
                    well_key(a) == well_key(b)
                }),
                4,
                true,
            ),
        ];
        let mut score = 0;
        let mut agreeing = 0;
        let mut named = false;
        for (agreement, weight, names) in checks {
            match agreement {
                Some(false) => return None,
                Some(true) => {
                    score += weight;
                    agreeing += 1;
                    named |= names;
                }
                None => {}
            }
        }
        if loose(&self.file_name, &file.file_name) == Some(true) {
            score += 1;
            agreeing += 1;
            named = true;
        }
        (named && agreeing >= 2).then_some(score)
    }

    /// True when both describe the same data: every keyword equal, whatever
    /// the files are called on disk.
    pub fn same_data(&self, other: &FileIdentity) -> bool {
        let strip = |identity: &FileIdentity| FileIdentity {
            file_name: None,
            ..identity.clone()
        };
        strip(self) == strip(other)
    }
}

/// A well name with its row in upper case and its column without leading
/// zeros, so that `a01`, `A1` and `A01` are one well.
fn well_key(well: &str) -> String {
    let well = well.trim();
    let split = well.find(|c: char| c.is_ascii_digit()).unwrap_or(well.len());
    let (row, column) = well.split_at(split);
    let digits = column.trim_start_matches('0');
    let column = if digits.is_empty() && !column.is_empty() {
        "0"
    } else if column.bytes().all(|b| b.is_ascii_digit()) {
        digits
    } else {
        column
    };
    format!("{}{}", row.to_ascii_uppercase(), column)
}

/// The decoded file name at the end of a `file:` address or a path.
pub(crate) fn uri_file_name(uri: &str) -> Option<String> {
    let last = uri.rsplit(['/', '\\']).next()?;
    let bytes = last.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|&b| (b as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    let name = String::from_utf8_lossy(&out).into_owned();
    (!name.is_empty()).then_some(name)
}

/// Where a sample's FCS file is among the files on offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// The file, as an index into the files given to [`relink`].
    Found {
        /// The best match. When several copies fit equally, the first whose
        /// name on disk matches, or else the first.
        file: usize,
        /// Other files holding the same data (copies of it).
        copies: Vec<usize>,
    },
    /// Several different files fit equally well. The user has to choose.
    Ambiguous(Vec<usize>),
    /// No file fits.
    Missing,
}

/// Finds the FCS file of each sample among `files`. The result has one
/// entry per sample, in order.
pub fn relink(samples: &[Sample], files: &[FileIdentity]) -> Vec<Link> {
    samples
        .iter()
        .map(|sample| link(&sample.identity, files))
        .collect()
}

/// Finds the file that fits `wanted` among `files`.
pub fn link(wanted: &FileIdentity, files: &[FileIdentity]) -> Link {
    let mut best: Vec<usize> = Vec::new();
    let mut best_score = 0;
    for (index, file) in files.iter().enumerate() {
        match wanted.score(file) {
            Some(score) if score > best_score => {
                best_score = score;
                best = vec![index];
            }
            Some(score) if score == best_score => best.push(index),
            _ => {}
        }
    }
    let Some((&first, rest)) = best.split_first() else {
        return Link::Missing;
    };
    if rest.iter().all(|&other| files[first].same_data(&files[other])) {
        Link::Found {
            file: first,
            copies: rest.to_vec(),
        }
    } else {
        Link::Ambiguous(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(name: &str, fil: &str, events: u64, time: &str, plate: &str, well: &str) -> FileIdentity {
        FileIdentity {
            file_name: Some(name.into()),
            fil: Some(fil.into()),
            events: Some(events),
            date: Some("20-OCT-2026".into()),
            start_time: Some(time.into()),
            end_time: None,
            cytometer: Some("FACSDiscover A8".into()),
            plate: Some(plate.into()),
            plate_name: None,
            well: Some(well.into()),
        }
    }

    #[test]
    fn plates_with_the_same_file_names_are_told_apart() {
        let wanted = identity(
            "A01-Sample_001.fcs",
            "A01-Sample_001.fcs",
            5000,
            "12:00:00",
            "Plate_002",
            "A01",
        );
        let files = [
            identity(
                "A01-Sample_001.fcs",
                "A01-Sample_001.fcs",
                7000,
                "11:00:00",
                "Plate_001",
                "A01",
            ),
            identity(
                "A01-Sample_001 2.fcs",
                "A01-Sample_001.fcs",
                5000,
                "12:00:00",
                "Plate_002",
                "A01",
            ),
        ];
        assert_eq!(
            link(&wanted, &files),
            Link::Found {
                file: 1,
                copies: vec![]
            }
        );
    }

    #[test]
    fn a_renamed_file_is_found_and_a_copy_is_reported() {
        let wanted = identity("A01.fcs", "A01.fcs", 5000, "12:00:00", "P1", "A1");
        let files = [
            identity("1c7e5a3b", "A01.fcs", 5000, "12:00:00", "P1", "A01"),
            identity("A01.fcs", "A01.fcs", 5000, "12:00:00", "P1", "A01"),
        ];
        // The copy whose name matches scores higher.
        assert_eq!(
            link(&wanted, &files),
            Link::Found {
                file: 1,
                copies: vec![]
            }
        );
        let renamed = [files[0].clone(), files[0].clone()];
        assert_eq!(
            link(&wanted, &renamed),
            Link::Found {
                file: 0,
                copies: vec![1]
            }
        );
    }

    #[test]
    fn different_files_that_fit_equally_are_ambiguous() {
        let wanted = FileIdentity {
            file_name: Some("tube.fcs".into()),
            events: Some(100),
            ..FileIdentity::default()
        };
        let mut a = wanted.clone();
        a.start_time = Some("10:00:00".into());
        let mut b = wanted.clone();
        b.start_time = Some("11:00:00".into());
        assert_eq!(link(&wanted, &[a, b]), Link::Ambiguous(vec![0, 1]));
    }

    #[test]
    fn too_little_agreement_is_no_match() {
        let wanted = identity("A01.fcs", "A01.fcs", 5000, "12:00:00", "P1", "A01");
        let only_count = FileIdentity {
            events: Some(5000),
            ..FileIdentity::default()
        };
        let other_day = FileIdentity {
            date: Some("21-OCT-2026".into()),
            ..wanted.clone()
        };
        assert_eq!(link(&wanted, &[only_count, other_day]), Link::Missing);
    }

    #[test]
    fn file_names_are_decoded() {
        assert_eq!(
            uri_file_name("file:/C:/Users/someone/My%20Data/A01%20Sample%201.fcs").as_deref(),
            Some("A01 Sample 1.fcs")
        );
        assert_eq!(
            uri_file_name("D:\\data\\tube 1.fcs").as_deref(),
            Some("tube 1.fcs")
        );
        assert_eq!(uri_file_name(""), None);
        assert_eq!(well_key("a01"), "A1");
        assert_eq!(well_key("H12"), "H12");
        assert_eq!(well_key("A00"), "A0");
    }
}
