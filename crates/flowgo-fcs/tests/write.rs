//! Files written by `FcsWriter` read back through `FcsFile`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use flowgo_fcs::write::{FcsWriter, WriteParameter};
use flowgo_fcs::{FcsFile, ReadOptions, Version};

fn written(parameters: &[WriteParameter], events: &[Vec<f32>], keywords: &[(String, String)]) -> Vec<u8> {
    let mut writer = FcsWriter::new(Vec::new(), parameters, events.len() as u64, keywords).unwrap();
    for event in events {
        writer.write_event(event).unwrap();
    }
    writer.finish().unwrap()
}

#[test]
fn round_trip() {
    let mut parameters = vec![
        WriteParameter::new("FSC-A", 262_143.5),
        WriteParameter::new("Comp-B5 (575)-A", 4_194_304.0),
    ];
    parameters[1].label = Some("CD3/PE".into());
    let events: Vec<Vec<f32>> = (0..1000)
        .map(|i| vec![i as f32 * 1.5, -(i as f32) / 7.0])
        .collect();
    let keywords = vec![
        ("$CYT".to_owned(), "Test/cytometer".to_owned()),
        ("$WELLID".to_owned(), "A01".to_owned()),
        ("EMPTY".to_owned(), String::new()),
        ("$TOT".to_owned(), "99".to_owned()),
        ("$P1N".to_owned(), "old".to_owned()),
    ];
    let bytes = written(&parameters, &events, &keywords);
    let file = FcsFile::from_source(bytes, &ReadOptions::default()).unwrap();
    assert_eq!(file.version(), Version::V3_1);
    assert!(file.warnings().is_empty(), "{:?}", file.warnings());
    assert_eq!(file.event_count(), 1000);
    assert_eq!(file.parameters().len(), 2);
    assert_eq!(file.parameters()[0].name, "FSC-A");
    assert_eq!(file.parameter_keyword(0, "R").unwrap().as_deref(), Some("262144"));
    assert_eq!(file.parameter_keyword(1, "S").unwrap().as_deref(), Some("CD3/PE"));
    assert_eq!(file.keyword("$CYT").unwrap().as_deref(), Some("Test/cytometer"));
    assert_eq!(file.keyword("$WELLID").unwrap().as_deref(), Some("A01"));
    assert_eq!(file.keyword("EMPTY").unwrap().as_deref(), Some(" "));
    assert_eq!(file.keyword("$TOT").unwrap().as_deref(), Some("1000"));
    let first: Vec<f32> = file.read_column(0).unwrap();
    let second: Vec<f32> = file.read_column(1).unwrap();
    for (at, event) in events.iter().enumerate() {
        assert_eq!(first[at], event[0]);
        assert_eq!(second[at], event[1]);
    }
}

#[test]
fn no_events() {
    let bytes = written(&[WriteParameter::new("A", 1024.0)], &[], &[]);
    let file = FcsFile::from_source(bytes, &ReadOptions::default()).unwrap();
    assert_eq!(file.event_count(), 0);
}

#[test]
fn offsets_settle_at_digit_boundaries() {
    // Keyword lengths that put the DATA offsets on either side of a new
    // digit, so the TEXT length must be worked out again.
    for pad in 0..40 {
        let keywords = vec![("PAD".to_owned(), "x".repeat(900 + pad))];
        let events = vec![vec![1.0f32, 2.0]; 3];
        let bytes = written(
            &[WriteParameter::new("A", 8.0), WriteParameter::new("B", 8.0)],
            &events,
            &keywords,
        );
        let file = FcsFile::from_source(bytes, &ReadOptions::default()).unwrap();
        assert!(file.warnings().is_empty(), "{:?}", file.warnings());
        assert_eq!(file.read_column::<f32>(1).unwrap(), vec![2.0; 3]);
    }
}

#[test]
fn large_files_leave_header_offsets_zero() {
    let parameters: Vec<WriteParameter> = (0..120)
        .map(|n| WriteParameter::new(format!("P{n}"), 1e6))
        .collect();
    // 300,000 events of 120 floats is 144 MB, past the HEADER's 8 digits.
    let writer = FcsWriter::new(Vec::new(), &parameters, 300_000, &[]).unwrap();
    let debug = format!("{writer:?}");
    assert!(debug.contains("FcsWriter"));
    let mut header = Vec::new();
    let writer = FcsWriter::new(&mut header, &parameters, 300_000, &[]).unwrap();
    drop(writer);
    let head = std::str::from_utf8(&header[..58]).unwrap();
    assert_eq!(&head[26..42], "       0       0");
    let text = String::from_utf8_lossy(&header[58..]);
    assert!(text.contains("/$ENDDATA/"));
}
