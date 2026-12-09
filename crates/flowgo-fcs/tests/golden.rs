//! Golden tests: this reader against open reference readers.
//!
//! `tests/data/public/` holds FCS files from the public test set of the
//! fcsparser project. `tests/data/golden/` holds a digest of each, produced by
//! `tools/reference/fcs_digest.py` from FlowIO (or fcsparser where FlowIO
//! cannot read the file). A digest carries a SHA-256 of all keywords and one
//! of every data column, so a match means every keyword and every value of
//! every event agrees with the reference reader.
//!
//! Private lab files are checked the same way with
//! `tools/reference/compare.py`, outside the repository.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::path::{Path, PathBuf};

use flowgo_fcs::{FcsFile, IntegerMask, ReadOptions, Version, WarningKind};

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("data")
}

/// Options that make this reader behave like the reference readers: the
/// standard's integer mask, and no supplemental TEXT (FlowIO ignores it).
fn reference_options() -> ReadOptions {
    let mut options = ReadOptions::default();
    options.integer_mask = IntegerMask::Standard;
    options.supplemental_text = false;
    options
}

#[test]
fn public_files_match_reference_digests() {
    let golden_dir = data_dir().join("golden");
    let mut checked = 0;
    let mut entries: Vec<_> = std::fs::read_dir(&golden_dir)
        .expect("golden directory")
        .map(|e| e.expect("entry").path())
        .collect();
    entries.sort();
    for golden_path in entries {
        let name = golden_path.file_name().and_then(|n| n.to_str()).expect("name");
        let Some(stem) = name
            .strip_suffix(".flowio.digest")
            .or_else(|| name.strip_suffix(".fcsparser.digest"))
        else {
            continue;
        };
        let fcs_path = data_dir().join("public").join(format!("{stem}.fcs"));
        let file = FcsFile::open_with(&fcs_path, &reference_options()).expect("fixture opens");
        let ours = common::digest::digest(&file).expect("digest");
        let ours: Vec<&str> = ours.lines().collect();
        let golden = std::fs::read_to_string(&golden_path).expect("golden file");
        let mut lines = 0;
        for line in golden.lines().filter(|l| !l.trim().is_empty()) {
            assert!(
                ours.contains(&line),
                "{name}: reference line not reproduced:\n  {line}\nour digest:\n  {}",
                ours.join("\n  ")
            );
            lines += 1;
        }
        // Every parameter must have been compared.
        assert!(
            lines >= file.parameters().len() + 3,
            "{name}: golden file is too short"
        );
        checked += 1;
    }
    assert_eq!(checked, 5, "expected five golden digests");
}

#[test]
fn supplemental_text_is_read_by_default() {
    let path = data_dir()
        .join("public")
        .join("macsquant_fcs3.1_supplemental_text.fcs");
    let primary_only = FcsFile::open_with(&path, &reference_options()).expect("open");
    let full = FcsFile::open(&path).expect("open");
    assert_eq!(full.version(), Version::V3_1);
    assert!(full.keywords().len() > primary_only.keywords().len());
    assert!(primary_only.keyword("@MB_SESSIONID").expect("io").is_none());
    assert!(full.keyword("@MB_SESSIONID").expect("io").is_some());
    assert!(full.warnings().is_empty(), "{:?}", full.warnings());
}

/// This instrument stores a ZIP archive where supplemental TEXT should be.
/// The reader skips it with a warning and still reads everything else.
#[test]
fn junk_supplemental_text_is_skipped() {
    let path = data_dir().join("public").join("cyflow_cube8_fcs3.0_int16.fcs");
    let file = FcsFile::open(&path).expect("open");
    assert!(
        file.warnings()
            .iter()
            .any(|w| w.kind == WarningKind::IgnoredKeyword)
    );
    assert_eq!(file.event_count(), 725);
    assert_eq!(file.parameters().len(), 10);
}

/// A file cut off after TEXT still opens for keyword access, reports zero
/// readable events and says why.
#[test]
fn header_only_file_opens_with_no_events() {
    let path = data_dir().join("public").join("cytek_header_only_fcs3.1.fcs");
    let file = FcsFile::open(&path).expect("open");
    assert_eq!(file.parameters().len(), 27);
    assert_eq!(file.event_count(), 0);
    assert!(
        file.warnings()
            .iter()
            .any(|w| w.kind == WarningKind::EventCountMismatch)
    );
    assert_eq!(
        file.keyword("$TOT").expect("io").as_deref().map(str::trim),
        Some("20000")
    );
    assert!(file.read_column::<f32>(0).expect("empty column").is_empty());
}
