//! Checks the reader against real lab files that are not in the repository.
//!
//! Lab data is private and is never committed. Point this test at it with
//! environment variables; with neither set, the test passes without doing
//! anything.
//!
//! * `FLOWGO_SAMPLE_MANIFEST`: a CSV with a header row and the columns
//!   `path, fcs_version, events, parameters, well` (others are ignored). Every
//!   listed file must open and agree with its row.
//! * `FLOWGO_SAMPLE_DIR`: a folder; every `*.fcs` file in it must open.
//!
//! Each file is read in full, every parameter of every event. Files from a BD
//! FACSDiscover A8 must also leave their large vendor record on disk.
//!
//! ```text
//! FLOWGO_SAMPLE_MANIFEST=/path/to/manifest.csv cargo test --release --test private_samples -- --nocapture
//! ```
//!
//! Value-for-value comparison with a reference reader is done by
//! `tools/reference/compare.py`.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use flowgo_fcs::FcsFile;

/// Splits one CSV line, honoring double quotes.
fn split_csv(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                fields.last_mut().unwrap().push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(String::new()),
            c => fields.last_mut().unwrap().push(c),
        }
    }
    fields
}

#[derive(Default)]
struct Totals {
    files: usize,
    events: u64,
    bytes: u64,
    max_index_bytes: usize,
    deferred: usize,
}

fn check(path: &Path, expected: Option<&HashMap<String, String>>, totals: &mut Totals) {
    let shown = path.display();
    let file = FcsFile::open(path).unwrap_or_else(|e| panic!("{shown}: {e}"));
    assert!(file.warnings().is_empty(), "{shown}: {:?}", file.warnings());

    if let Some(row) = expected {
        let want = |column: &str| row.get(column).map(|v| v.trim()).filter(|v| !v.is_empty());
        if let Some(v) = want("fcs_version") {
            assert_eq!(file.version().to_string(), v, "{shown}: version");
        }
        if let Some(v) = want("events") {
            assert_eq!(file.event_count(), v.parse::<u64>().unwrap(), "{shown}: events");
        }
        if let Some(v) = want("parameters") {
            assert_eq!(
                file.parameters().len(),
                v.parse::<usize>().unwrap(),
                "{shown}: parameters"
            );
        }
        if let Some(v) = want("well") {
            let well = ["$WELLID", "WELL ID"]
                .iter()
                .find_map(|k| file.keyword(k).unwrap())
                .unwrap_or_else(|| panic!("{shown}: no well keyword"));
            assert_eq!(well.trim(), v, "{shown}: well");
        }
    }

    // Read every value of every event, block by block.
    let mut seen = 0u64;
    let mut column = Vec::<f32>::new();
    let mut reader = file.events();
    while let Some(block) = reader.next_block().unwrap_or_else(|e| panic!("{shown}: {e}")) {
        for p in 0..file.parameters().len() {
            column.clear();
            block
                .column(p, &mut column)
                .unwrap_or_else(|e| panic!("{shown}: {e}"));
            assert_eq!(column.len(), block.len());
        }
        seen += block.len() as u64;
    }
    assert_eq!(seen, file.event_count(), "{shown}: events read");

    let cytometer = file.keyword("$CYT").unwrap().unwrap_or_default().into_owned();
    if cytometer.contains("FACSDiscover") {
        let record = file
            .keywords()
            .get("BDCHORUSDATARECORD")
            .unwrap_or_else(|| panic!("{shown}: no BDCHORUSDATARECORD"));
        assert!(record.is_deferred(), "{shown}: vendor record was loaded eagerly");
        assert!(
            record.stored_len() > 100_000,
            "{shown}: vendor record is unexpectedly small"
        );
        let index = file.keywords().resident_bytes();
        assert!(index < 160 * 1024, "{shown}: keyword index holds {index} bytes");
        // It is still there when asked for.
        let value = file.keyword_value(record).unwrap();
        assert_eq!(value.len() as u64, record.stored_len());
    }

    totals.files += 1;
    totals.events += file.event_count();
    totals.bytes += file.file_size();
    totals.max_index_bytes = totals.max_index_bytes.max(file.keywords().resident_bytes());
    totals.deferred += file.keywords().iter().filter(|k| k.is_deferred()).count();
}

#[test]
fn private_sample_files_parse() {
    let manifest = std::env::var_os("FLOWGO_SAMPLE_MANIFEST").map(PathBuf::from);
    let dir = std::env::var_os("FLOWGO_SAMPLE_DIR").map(PathBuf::from);
    if manifest.is_none() && dir.is_none() {
        eprintln!("FLOWGO_SAMPLE_MANIFEST and FLOWGO_SAMPLE_DIR are not set; nothing to check");
        return;
    }
    let mut totals = Totals::default();

    if let Some(manifest) = manifest {
        let text = std::fs::read_to_string(&manifest).expect("manifest");
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        let header = split_csv(lines.next().expect("header row"));
        for line in lines {
            let row: HashMap<String, String> = header.iter().cloned().zip(split_csv(line)).collect();
            let path = PathBuf::from(row.get("path").expect("path column"));
            check(&path, Some(&row), &mut totals);
        }
    }
    if let Some(dir) = dir {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("sample directory")
            .map(|e| e.expect("entry").path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("fcs")))
            .collect();
        paths.sort();
        assert!(!paths.is_empty(), "{}: no .fcs files", dir.display());
        for path in paths {
            check(&path, None, &mut totals);
        }
    }

    eprintln!(
        "{} files, {} events, {:.1} MB read; largest keyword index {} KB; {} keyword values left on disk",
        totals.files,
        totals.events,
        totals.bytes as f64 / 1e6,
        totals.max_index_bytes / 1024,
        totals.deferred
    );
}
