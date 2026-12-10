//! The file names BD CellView Image Extractor gives its TIFFs.

use std::path::Path;

/// The sample and event a cell image file belongs to, read from its name.
///
/// BD CellView Image Extractor names each file after the sample and the
/// event, with the event number as eight digits: `Sample_001_00002934.tiff`
/// is event 2934 of `Sample_001`.
///
/// The event number is taken as written. Whether the first event of a sample
/// is number 0 or number 1 has not been checked against an FCS file yet, so
/// nothing here converts it to a row of the FCS file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EventImageName {
    /// The sample name, the part before the last underscore.
    pub sample: String,
    /// The event number, the digits after the last underscore.
    pub event: u64,
}

impl EventImageName {
    /// Reads the sample and the event number from a file name or a path.
    ///
    /// Returns `None` when the name is not `<sample>_<digits>.tiff` (or
    /// `.tif`, in either case) with at least eight digits. Fewer digits are
    /// taken to be part of a sample name, as in `Sample_001.tiff`.
    pub fn parse(path: impl AsRef<Path>) -> Option<Self> {
        let name = path.as_ref().file_name()?.to_str()?;
        let (stem, extension) = name.rsplit_once('.')?;
        if !extension.eq_ignore_ascii_case("tiff") && !extension.eq_ignore_ascii_case("tif") {
            return None;
        }
        let (sample, digits) = stem.rsplit_once('_')?;
        if sample.is_empty() || digits.len() < 8 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let event = digits.parse().ok()?;
        Some(Self {
            sample: sample.to_owned(),
            event,
        })
    }

    /// The file name the extractor gives this event: the sample, an
    /// underscore, the event number as eight digits and `.tiff`.
    pub fn file_name(&self) -> String {
        format!("{}_{:08}.tiff", self.sample, self.event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_name_the_extractor_writes() {
        let name = EventImageName::parse("Sample_001_00002934.tiff").unwrap();
        assert_eq!(
            name,
            EventImageName {
                sample: "Sample_001".to_owned(),
                event: 2934
            }
        );
        assert_eq!(name.file_name(), "Sample_001_00002934.tiff");
    }

    #[test]
    fn reads_the_name_from_a_path_and_other_spellings() {
        let name = EventImageName::parse("/data/plate 1/00000000/A01-Sample_001_00000000.TIF").unwrap();
        assert_eq!(name.sample, "A01-Sample_001");
        assert_eq!(name.event, 0);
        let long = EventImageName::parse("tube_123456789.tif").unwrap();
        assert_eq!(long.event, 123_456_789);
        assert_eq!(long.file_name(), "tube_123456789.tiff");
    }

    #[test]
    fn rejects_names_that_are_not_event_images() {
        for name in [
            "Sample_001.tiff",
            "Sample_001_00002934.png",
            "Sample_001_00002934",
            "_00002934.tiff",
            "Sample_.tiff",
            "Sample_12a4.tiff",
            "Sample_99999999999999999999999.tiff",
            "",
        ] {
            assert_eq!(EventImageName::parse(name), None, "{name}");
        }
    }
}
