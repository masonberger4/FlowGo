//! Reader behavior on synthetic files, one test per dialect or quirk.
//!
//! Each quirk here was seen in a real file. The synthetic versions keep the
//! regression tests free of private data.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{Col, Rng, Spec};
use flowgo_fcs::{
    Amplification, DataType, DelimiterMode, FcsError, FcsFile, IntegerMask, ReadOptions, Version, WarningKind,
};

fn assert_columns_match(spec: &Spec, file: &FcsFile<Vec<u8>>) {
    assert_eq!(file.event_count() as usize, spec.events());
    assert_eq!(file.parameters().len(), spec.columns.len());
    for (i, (name, col)) in spec.columns.iter().enumerate() {
        assert_eq!(file.parameters()[i].name, *name);
        let got: Vec<f64> = file.read_column(i).expect("column");
        assert_eq!(got, col.as_f64(), "column {name}");
    }
}

fn has_warning(file: &FcsFile<Vec<u8>>, kind: WarningKind) -> bool {
    file.warnings().iter().any(|w| w.kind == kind)
}

#[test]
fn float_little_endian_fcs31() {
    let mut rng = Rng(1);
    let spec = Spec {
        columns: vec![
            ("FSC-A", Col::F32(rng.f32s(500))),
            ("SSC-A", Col::F32(rng.f32s(500))),
        ],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.version(), Version::V3_1);
    assert!(file.warnings().is_empty(), "{:?}", file.warnings());
    assert_columns_match(&spec, &file);
    assert_eq!(file.parameters()[0].data_type, DataType::Float);
    assert_eq!(file.parameters()[0].amplification, Amplification::Linear);
    assert_eq!(file.parameter_index("SSC-A"), Some(1));
    assert_eq!(file.layout().event_bytes(), 8);
}

/// BD FACSDiva (LSRFortessa): FCS 3.0, big-endian floats, form-feed delimiter,
/// numbers padded with spaces, vendor keywords without `$`.
#[test]
fn float_big_endian_fcs30_diva_style() {
    let mut rng = Rng(2);
    let spec = Spec {
        version: "FCS3.0",
        delimiter: 0x0C,
        byteord: "4,3,2,1",
        columns: vec![
            ("FSC-A", Col::F32(rng.f32s(300))),
            ("Time", Col::F32(rng.f32s(300))),
        ],
        extra: vec![
            ("SPILL".into(), "1,FSC-A,1".into()),
            ("WELL ID".into(), "A09".into()),
            ("P1DISPLAY".into(), "LIN".into()),
            ("$P1V".into(), "450".into()),
        ],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.version(), Version::V3_0);
    assert_eq!(file.keywords().delimiter(), 0x0C);
    assert_columns_match(&spec, &file);
    assert_eq!(file.keyword("well id").expect("io").as_deref(), Some("A09"));
    assert_eq!(
        file.parameter_keyword(0, "DISPLAY").expect("io").as_deref(),
        Some("LIN")
    );
    assert_eq!(
        file.parameter_keyword(0, "V").expect("io").as_deref(),
        Some("450")
    );
    assert_eq!(file.parameter_keyword(1, "V").expect("io"), None);
}

/// BD FACSDiscover A8: FCS 3.2, float data with 32-bit integer parameters via
/// `$PnDATATYPE`, carriage-return delimiter, and one huge vendor keyword.
#[test]
fn mixed_datatypes_fcs32_with_large_keyword() {
    let mut rng = Rng(3);
    let blob: String = (0..340_000).map(|i| char::from(b' ' + (i % 90) as u8)).collect();
    let spec = Spec {
        version: "FCS3.2",
        delimiter: b'\r',
        columns: vec![
            ("FSC-A", Col::F32(rng.f32s(1000))),
            (
                "SaturatedChannels",
                Col::UInt {
                    bits: 32,
                    range: "4294967296".into(),
                    values: rng.uints(1000, u64::from(u32::MAX)),
                },
            ),
            ("V7 (530)-A", Col::F32(rng.f32s(1000))),
        ],
        extra: vec![
            ("$CYT".into(), "FACSDiscover A8".into()),
            ("BDCHORUSDATARECORD".into(), blob.clone()),
            ("$WELLID".into(), "A11".into()),
        ],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.version(), Version::V3_2);
    assert!(file.warnings().is_empty(), "{:?}", file.warnings());
    assert_columns_match(&spec, &file);
    assert_eq!(file.parameters()[0].data_type, DataType::Float);
    assert_eq!(file.parameters()[1].data_type, DataType::Integer);

    // The blob is not in memory after opening, and is still readable.
    let record = file.keywords().get("BDCHORUSDATARECORD").expect("present");
    assert!(record.is_deferred());
    assert_eq!(record.stored_len(), blob.len() as u64);
    let resident = file.keywords().resident_bytes();
    assert!(resident < 4096, "keyword index holds {resident} bytes");
    assert_eq!(
        file.keyword("BDCHORUSDATARECORD").expect("io").as_deref(),
        Some(blob.as_str())
    );
    // Keywords after the blob are found.
    assert_eq!(file.keyword("$WELLID").expect("io").as_deref(), Some("A11"));
}

/// Bio-Rad ZE5: FCS 3.1, 32-bit integers, `*` delimiter, zero-padded numbers,
/// a DATA end offset one byte too large, and values above an odd `$PnR`.
#[test]
fn ze5_style_integers() {
    let mut rng = Rng(4);
    let mut timer = rng.uints(200, u64::from(u32::MAX));
    timer[0] = 0x8000_0001;
    timer[1] = 0xFFFF_FFFF;
    let spec = Spec {
        delimiter: b'*',
        datatype: 'I',
        zero_pad: true,
        end_off_by_one: true,
        columns: vec![
            (
                "T0",
                Col::UInt {
                    bits: 32,
                    range: "2147483647".into(),
                    values: timer.clone(),
                },
            ),
            (
                "FS00-A",
                Col::UInt {
                    bits: 32,
                    range: "2147483647".into(),
                    values: rng.uints(200, 0x7FFF_FFFE),
                },
            ),
        ],
        extra: vec![
            ("$CYT".into(), "YETI".into()),
            ("$P2S".into(), "FSC 488/10-A".into()),
        ],
        ..Spec::default()
    };
    let bytes = spec.build();
    // The declared end really is the file size, one past the last byte.
    let file = spec.open();
    assert_eq!(file.header().data.end, bytes.len() as u64);
    assert!(file.warnings().is_empty(), "{:?}", file.warnings());
    assert_columns_match(&spec, &file);
    assert_eq!(file.parameters()[1].label.as_deref(), Some("FSC 488/10-A"));
    assert_eq!(file.parameters()[0].label, None);

    // The standard's mask would wrap the timer words.
    let mut strict = ReadOptions::default();
    strict.integer_mask = IntegerMask::Standard;
    let masked: Vec<f64> = spec.open_with(&strict).read_column(0).expect("column");
    assert_eq!(masked[0], 1.0);
    assert_eq!(masked[1], f64::from(0x7FFF_FFFFu32));
}

/// Old 10-bit data in 16-bit storage with junk in the unused high bits.
#[test]
fn ten_bit_data_is_masked_fcs20() {
    let clean: Vec<u64> = (0..100).map(|i| i * 10).collect();
    let dirty: Vec<u64> = clean.iter().map(|v| v | 0xFC00).collect();
    let spec = Spec {
        version: "FCS2.0",
        byteord: "2,1",
        datatype: 'I',
        text_offsets: false,
        columns: vec![(
            "FL1-H",
            Col::UInt {
                bits: 16,
                range: "1024".into(),
                values: dirty.clone(),
            },
        )],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.version(), Version::V2_0);
    let got: Vec<f64> = file.read_column(0).expect("column");
    assert_eq!(got, clean.iter().map(|&v| v as f64).collect::<Vec<_>>());

    let mut raw = ReadOptions::default();
    raw.integer_mask = IntegerMask::Off;
    let got: Vec<f64> = spec.open_with(&raw).read_column(0).expect("column");
    assert_eq!(got, dirty.iter().map(|&v| v as f64).collect::<Vec<_>>());
}

#[test]
fn integer_widths_and_byte_orders() {
    let mut rng = Rng(5);
    for byteord in ["1,2,3,4", "4,3,2,1"] {
        let spec = Spec {
            byteord,
            datatype: 'I',
            columns: vec![
                (
                    "a",
                    Col::UInt {
                        bits: 8,
                        range: "256".into(),
                        values: rng.uints(64, 255),
                    },
                ),
                (
                    "b",
                    Col::UInt {
                        bits: 24,
                        range: "16777216".into(),
                        values: rng.uints(64, 0xFF_FFFF),
                    },
                ),
                (
                    "c",
                    Col::UInt {
                        bits: 64,
                        range: "18446744073709551616".into(),
                        values: rng.uints(64, 1 << 52),
                    },
                ),
                (
                    "d",
                    Col::UInt {
                        bits: 16,
                        range: "65536".into(),
                        values: rng.uints(64, 65535),
                    },
                ),
            ],
            ..Spec::default()
        };
        assert_columns_match(&spec, &spec.open());
    }
}

#[test]
fn mixed_byte_order_integers() {
    let mut rng = Rng(6);
    let spec = Spec {
        version: "FCS2.0",
        byteord: "3,4,1,2",
        datatype: 'I',
        columns: vec![(
            "x",
            Col::UInt {
                bits: 32,
                range: "4294967296".into(),
                values: rng.uints(50, u64::from(u32::MAX)),
            },
        )],
        ..Spec::default()
    };
    assert_columns_match(&spec, &spec.open());
}

#[test]
fn doubles_and_ascii() {
    let spec = Spec {
        datatype: 'D',
        byteord: "4,3,2,1",
        columns: vec![("x", Col::F64(vec![0.0, -1.5e300, 3.25, f64::MIN_POSITIVE]))],
        ..Spec::default()
    };
    assert_columns_match(&spec, &spec.open());

    let spec = Spec {
        version: "FCS2.0",
        datatype: 'A',
        columns: vec![
            (
                "x",
                Col::Ascii {
                    width: 5,
                    values: vec![0, 7, 1023, 99999],
                },
            ),
            (
                "y",
                Col::Ascii {
                    width: 3,
                    values: vec![1, 22, 333, 4],
                },
            ),
        ],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.parameters()[0].data_type, DataType::Ascii);
    assert_columns_match(&spec, &file);
}

/// Files over 99,999,999 bytes leave the HEADER offsets zero.
#[test]
fn data_offsets_only_in_text() {
    let mut rng = Rng(7);
    let spec = Spec {
        header_offsets: false,
        columns: vec![("x", Col::F32(rng.f32s(40)))],
        ..Spec::default()
    };
    let file = spec.open();
    assert!(file.header().data.is_empty());
    assert!(file.warnings().is_empty(), "{:?}", file.warnings());
    assert_columns_match(&spec, &file);
}

#[test]
fn empty_values_fall_back_to_split_mode() {
    let mut rng = Rng(8);
    let spec = Spec {
        escape: false,
        columns: vec![("x", Col::F32(rng.f32s(10)))],
        extra: vec![
            ("EMPTY".into(), String::new()),
            ("AFTER".into(), "yes".into()),
            ("LAST".into(), String::new()),
        ],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.keywords().delimiter_mode(), DelimiterMode::Split);
    assert!(has_warning(&file, WarningKind::EmptyValueDelimiters));
    assert_eq!(file.keyword("EMPTY").expect("io").as_deref(), Some(""));
    assert_eq!(file.keyword("AFTER").expect("io").as_deref(), Some("yes"));
    assert_eq!(file.keyword("LAST").expect("io").as_deref(), Some(""));
    assert_columns_match(&spec, &file);
}

#[test]
fn escaped_delimiters_in_values() {
    let mut rng = Rng(9);
    let spec = Spec {
        columns: vec![("x", Col::F32(rng.f32s(10)))],
        extra: vec![
            ("PATH".into(), "C:/data/run 1/a.fcs".into()),
            ("$SRC".into(), "a/b".into()),
        ],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.keywords().delimiter_mode(), DelimiterMode::Escaped);
    assert_eq!(
        file.keyword("PATH").expect("io").as_deref(),
        Some("C:/data/run 1/a.fcs")
    );
    assert_eq!(file.keyword("$SRC").expect("io").as_deref(), Some("a/b"));
    assert!(file.warnings().is_empty(), "{:?}", file.warnings());
}

#[test]
fn truncated_data_yields_whole_events_and_a_warning() {
    let mut rng = Rng(10);
    let spec = Spec {
        truncate: 13,
        columns: vec![("x", Col::F32(rng.f32s(100))), ("y", Col::F32(rng.f32s(100)))],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.event_count(), 98);
    assert!(has_warning(&file, WarningKind::EventCountMismatch));
    assert!(has_warning(&file, WarningKind::SegmentPastEnd));
    let got: Vec<f64> = file.read_column(1).expect("column");
    assert_eq!(got, spec.columns[1].1.as_f64()[..98]);
}

#[test]
fn missing_tot_and_missing_final_delimiter() {
    let mut rng = Rng(11);
    let spec = Spec {
        version: "FCS2.0",
        tot: Some(None),
        final_delimiter: false,
        columns: vec![("x", Col::F32(rng.f32s(25)))],
        extra: vec![("LAST".into(), "value".into())],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.event_count(), 25);
    assert!(has_warning(&file, WarningKind::DefaultedKeyword));
    assert_eq!(file.keyword("LAST").expect("io").as_deref(), Some("value"));
    assert_columns_match(&spec, &file);
}

#[test]
fn tot_larger_than_data_is_clamped() {
    let mut rng = Rng(12);
    let spec = Spec {
        tot: Some(Some(1_000_000_000_000)),
        columns: vec![("x", Col::F32(rng.f32s(25)))],
        ..Spec::default()
    };
    let file = spec.open();
    assert_eq!(file.event_count(), 25);
    assert!(has_warning(&file, WarningKind::EventCountMismatch));
}

#[test]
fn header_and_text_offsets_disagree() {
    let mut rng = Rng(13);
    let spec = Spec {
        columns: vec![("x", Col::F32(rng.f32s(25)))],
        ..Spec::default()
    };
    let mut bytes = spec.build();
    // Corrupt $ENDDATA in TEXT; the HEADER stays right.
    let at = bytes.windows(9).position(|w| w == b"$ENDDATA/").expect("keyword") + 9;
    bytes[at..at + 12].copy_from_slice(b"         999");
    let file = FcsFile::from_source(bytes, &ReadOptions::default()).expect("open");
    assert!(has_warning(&file, WarningKind::DataOffsetMismatch));
    let got: Vec<f64> = file.read_column(0).expect("column");
    assert_eq!(got, spec.columns[0].1.as_f64());
}

#[test]
fn several_datasets_in_one_file() {
    let mut rng = Rng(14);
    let second = Spec {
        columns: vec![("b", Col::F32(rng.f32s(7)))],
        ..Spec::default()
    };
    let mut first = Spec {
        columns: vec![("a", Col::F32(rng.f32s(5)))],
        ..Spec::default()
    };
    first.next_data = first.build().len() as u64;
    let mut bytes = first.build();
    bytes.extend_from_slice(&second.build());

    let one = FcsFile::from_source(bytes.as_slice(), &ReadOptions::default()).expect("first");
    assert_eq!(one.event_count(), 5);
    let next = one.next_dataset_offset().expect("second data set");
    let two = FcsFile::from_source_at(bytes.as_slice(), next, &ReadOptions::default()).expect("second");
    assert_eq!(two.dataset_offset(), next);
    assert_eq!(two.parameters()[0].name, "b");
    let got: Vec<f64> = two.read_column(0).expect("column");
    assert_eq!(got, second.columns[0].1.as_f64());
    assert_eq!(two.next_dataset_offset(), None);
}

#[test]
fn block_reading_matches_whole_columns() {
    let mut rng = Rng(15);
    let spec = Spec {
        columns: vec![("x", Col::F32(rng.f32s(1003))), ("y", Col::F32(rng.f32s(1003)))],
        ..Spec::default()
    };
    let file = spec.open();
    let whole: Vec<f32> = file.read_column(1).expect("column");

    let mut pieces = Vec::<f32>::new();
    let mut reader = file.events_in(0..file.event_count(), 100).expect("range");
    let mut blocks = 0;
    while let Some(block) = reader.next_block().expect("block") {
        assert_eq!(block.first_event() as usize, pieces.len());
        assert_eq!(block.raw().len(), block.len() * 8);
        block.column(1, &mut pieces).expect("decode");
        blocks += 1;
    }
    assert_eq!(blocks, 11);
    assert_eq!(pieces, whole);

    let mut reader = file.events_in(500..503, 2).expect("range");
    let block = reader.next_block().expect("block").expect("some");
    assert_eq!(block.len(), 2);
    assert_eq!(block.value(1, 1).expect("value"), f64::from(whole[501]));
    assert!(block.value(2, 1).is_err());
    assert!(block.value(0, 2).is_err());
    assert_eq!(reader.remaining(), 1);

    assert!(file.events_in(0..2000, 10).is_err());
    assert!(file.events_in(0..10, 0).is_err());
    assert!(file.read_column::<f32>(2).is_err());
    let both = file.read_columns::<f64>(&[1, 0]).expect("columns");
    assert_eq!(both[1], spec.columns[0].1.as_f64());
}

#[test]
fn amplification_and_gain_keywords() {
    let spec = Spec {
        datatype: 'I',
        columns: vec![(
            "FL1-H",
            Col::UInt {
                bits: 16,
                range: "1024".into(),
                values: vec![0, 256, 1023],
            },
        )],
        extra: vec![("$P1E".into(), "4.0,0".into()), ("$P1G".into(), "2".into())],
        ..Spec::default()
    };
    let file = spec.open();
    let p = &file.parameters()[0];
    // The later $P1E wins, and an offset of 0 reads as 1.
    assert_eq!(
        p.amplification,
        Amplification::Log {
            decades: 4.0,
            offset: 1.0
        }
    );
    assert_eq!(p.gain, 2.0);
    let scale = flowgo_fcs::scale::ChannelScale::standard(p);
    assert!((scale.apply(256.0) - 10.0).abs() < 1e-12);
}

#[test]
fn unsupported_features_are_reported() {
    let base = || Spec {
        datatype: 'I',
        columns: vec![(
            "x",
            Col::UInt {
                bits: 16,
                range: "1024".into(),
                values: vec![1, 2, 3],
            },
        )],
        ..Spec::default()
    };
    let open = |spec: Spec| FcsFile::from_source(spec.build(), &ReadOptions::default());

    let histogram = Spec { mode: "C", ..base() };
    assert!(matches!(open(histogram), Err(FcsError::Unsupported(_))));

    let odd_bits = Spec {
        extra: vec![("$P1B".into(), "10".into())],
        ..base()
    };
    assert!(matches!(open(odd_bits), Err(FcsError::Unsupported(_))));

    let delimited = Spec {
        extra: vec![("$P1B".into(), "*".into())],
        ..base()
    };
    assert!(matches!(open(delimited), Err(FcsError::Unsupported(_))));

    let bad_type = Spec {
        extra: vec![("$DATATYPE".into(), "Q".into())],
        ..base()
    };
    assert!(matches!(open(bad_type), Err(FcsError::BadKeyword { .. })));

    let huge_par = Spec {
        extra: vec![("$PAR".into(), "4000000000".into())],
        ..base()
    };
    assert!(matches!(open(huge_par), Err(FcsError::BadKeyword { .. })));

    let missing_bits = Spec {
        extra: vec![("$PAR".into(), "2".into())],
        ..base()
    };
    assert!(matches!(open(missing_bits), Err(FcsError::MissingKeyword(_))));
}

#[test]
fn not_fcs_inputs_are_errors() {
    let open = |bytes: &[u8]| FcsFile::from_source(bytes.to_vec(), &ReadOptions::default());
    assert!(matches!(open(b""), Err(FcsError::NotFcs)));
    assert!(matches!(open(b"FCS"), Err(FcsError::NotFcs)));
    assert!(matches!(
        open(b"<?xml version=\"1.0\"?><Workspace/>"),
        Err(FcsError::NotFcs)
    ));
    assert!(matches!(open(b"FCS3.1    "), Err(FcsError::BadHeader(_))));
    assert!(matches!(
        open(b"FCS3.1          58     100       0       0       0       0"),
        Err(FcsError::BadHeader(_))
    ));
    assert!(matches!(
        open(b"FCS9.9    "),
        Err(FcsError::UnsupportedVersion(_))
    ));
}

#[test]
fn keyword_limit_and_inline_limit() {
    let mut rng = Rng(16);
    let spec = Spec {
        columns: vec![("x", Col::F32(rng.f32s(4)))],
        extra: (0..50)
            .map(|i| (format!("K{i}"), format!("value number {i}")))
            .collect(),
        ..Spec::default()
    };
    let mut tight = ReadOptions::default();
    tight.max_keywords = 20;
    assert!(matches!(
        FcsFile::from_source(spec.build(), &tight),
        Err(FcsError::LimitExceeded(_))
    ));

    // With a tiny inline limit every value is deferred, and all still read.
    let mut lazy = ReadOptions::default();
    lazy.inline_value_limit = 0;
    let file = spec.open_with(&lazy);
    assert!(
        file.keywords()
            .iter()
            .all(|k| k.is_deferred() || k.stored_len() == 0)
    );
    assert_eq!(
        file.keyword("K49").expect("io").as_deref(),
        Some("value number 49")
    );
    assert_columns_match(&spec, &file);
}

#[test]
fn files_open_from_disk_and_are_shareable() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<FcsFile<std::fs::File>>();

    let mut rng = Rng(17);
    let spec = Spec {
        columns: vec![("x", Col::F32(rng.f32s(2000)))],
        ..Spec::default()
    };
    let path = std::env::temp_dir().join(format!("flowgo-fcs-test-{}.fcs", std::process::id()));
    std::fs::write(&path, spec.build()).expect("write");
    let file = FcsFile::open(&path).expect("open");
    assert_eq!(file.file_size(), spec.build().len() as u64);

    // Several threads can read one open file.
    let expected = spec.columns[0].1.as_f64();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let got: Vec<f64> = file.read_column(0).expect("column");
                assert_eq!(got, expected);
            });
        }
    });
    drop(file);
    let _ = std::fs::remove_file(&path);

    assert!(matches!(FcsFile::open(&path), Err(FcsError::Io(_))));
}
