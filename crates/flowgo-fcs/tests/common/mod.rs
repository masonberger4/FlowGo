//! Shared test support: a small FCS writer for building synthetic files, and
//! the digest used for comparison with reference readers.
//!
//! The writer exists only for tests. It can produce the quirks seen in real
//! files, so each one has a regression test that needs no private data.

#![allow(
    dead_code,
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

pub mod digest;

use flowgo_fcs::{FcsFile, ReadOptions};

/// The values of one synthetic parameter.
#[derive(Clone, Debug)]
pub enum Col {
    F32(Vec<f32>),
    F64(Vec<f64>),
    /// Unsigned integers stored in `bits` bits with `$PnR = range`.
    UInt {
        bits: u32,
        range: String,
        values: Vec<u64>,
    },
    /// Fixed-width ASCII numbers.
    Ascii {
        width: usize,
        values: Vec<u64>,
    },
}

impl Col {
    fn len(&self) -> usize {
        match self {
            Col::F32(v) => v.len(),
            Col::F64(v) => v.len(),
            Col::UInt { values, .. } => values.len(),
            Col::Ascii { values, .. } => values.len(),
        }
    }

    fn type_code(&self) -> char {
        match self {
            Col::F32(_) => 'F',
            Col::F64(_) => 'D',
            Col::UInt { .. } => 'I',
            Col::Ascii { .. } => 'A',
        }
    }

    fn bits(&self) -> u32 {
        match self {
            Col::F32(_) => 32,
            Col::F64(_) => 64,
            Col::UInt { bits, .. } => *bits,
            Col::Ascii { width, .. } => *width as u32,
        }
    }

    fn range(&self) -> String {
        match self {
            Col::F32(_) | Col::F64(_) => "262144".into(),
            Col::UInt { range, .. } => range.clone(),
            Col::Ascii { width, .. } => 10u64.pow(*width as u32).to_string(),
        }
    }

    /// The values as the reader should return them when nothing is masked.
    pub fn as_f64(&self) -> Vec<f64> {
        match self {
            Col::F32(v) => v.iter().map(|&x| f64::from(x)).collect(),
            Col::F64(v) => v.clone(),
            Col::UInt { values, .. } | Col::Ascii { values, .. } => {
                values.iter().map(|&x| x as f64).collect()
            }
        }
    }
}

/// Description of a synthetic FCS file.
#[derive(Clone, Debug)]
pub struct Spec {
    pub version: &'static str,
    pub delimiter: u8,
    /// `$BYTEORD` value, for example `1,2,3,4`.
    pub byteord: &'static str,
    /// `$DATATYPE`. Columns of another type get a `$PnDATATYPE` keyword.
    pub datatype: char,
    pub columns: Vec<(&'static str, Col)>,
    /// Extra keywords, written after the standard ones.
    pub extra: Vec<(String, String)>,
    /// Write DATA offsets into the HEADER (false leaves them zero).
    pub header_offsets: bool,
    /// Write `$BEGINDATA` and `$ENDDATA`.
    pub text_offsets: bool,
    /// Declare the DATA end one byte too far, as Bio-Rad ZE5 files do.
    pub end_off_by_one: bool,
    /// Override `$TOT`; `Some(None)` omits the keyword.
    pub tot: Option<Option<u64>>,
    /// End TEXT with a delimiter.
    pub final_delimiter: bool,
    /// Write delimiters inside values doubled, as the standard requires.
    pub escape: bool,
    /// Zero-pad numeric keywords to 12 digits.
    pub zero_pad: bool,
    /// Drop this many bytes from the end of DATA.
    pub truncate: usize,
    /// `$MODE` value.
    pub mode: &'static str,
    /// `$NEXTDATA` value.
    pub next_data: u64,
}

impl Default for Spec {
    fn default() -> Self {
        Spec {
            version: "FCS3.1",
            delimiter: b'/',
            byteord: "1,2,3,4",
            datatype: 'F',
            columns: Vec::new(),
            extra: Vec::new(),
            header_offsets: true,
            text_offsets: true,
            end_off_by_one: false,
            tot: None,
            final_delimiter: true,
            escape: true,
            zero_pad: false,
            truncate: 0,
            mode: "L",
            next_data: 0,
        }
    }
}

/// Significance (0 = least) of each stored byte for a `$BYTEORD` string.
fn significance(byteord: &str, width: usize) -> Vec<usize> {
    let listed: Vec<usize> = byteord
        .split(',')
        .map(|p| p.trim().parse::<usize>().unwrap() - 1)
        .collect();
    let ascending = listed.windows(2).all(|w| w[0] < w[1]);
    let descending = listed.windows(2).all(|w| w[0] > w[1]);
    if ascending {
        (0..width).collect()
    } else if descending {
        (0..width).rev().collect()
    } else {
        assert_eq!(listed.len(), width, "mixed byte order must match the value width");
        listed
    }
}

fn put_uint(out: &mut Vec<u8>, value: u64, width: usize, byteord: &str) {
    for s in significance(byteord, width) {
        out.push((value >> (8 * s)) as u8);
    }
}

impl Spec {
    pub fn events(&self) -> usize {
        self.columns.first().map_or(0, |(_, c)| c.len())
    }

    fn data(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for e in 0..self.events() {
            for (_, col) in &self.columns {
                match col {
                    Col::F32(v) => put_uint(&mut out, u64::from(v[e].to_bits()), 4, self.byteord),
                    Col::F64(v) => put_uint(&mut out, v[e].to_bits(), 8, self.byteord),
                    Col::UInt { bits, values, .. } => {
                        put_uint(&mut out, values[e], (*bits / 8) as usize, self.byteord)
                    }
                    Col::Ascii { width, values } => {
                        out.extend_from_slice(format!("{:>w$}", values[e], w = *width).as_bytes())
                    }
                }
            }
        }
        out.truncate(out.len() - self.truncate.min(out.len()));
        out
    }

    fn text(&self, data_begin: u64, data_end: u64) -> Vec<u8> {
        let num = |v: u64| {
            if self.zero_pad {
                format!("{v:012}")
            } else {
                format!("{v:>12}")
            }
        };
        let mut pairs: Vec<(String, String)> = vec![
            ("$BEGINANALYSIS".into(), num(0)),
            ("$ENDANALYSIS".into(), num(0)),
            ("$BEGINSTEXT".into(), num(0)),
            ("$ENDSTEXT".into(), num(0)),
        ];
        if self.text_offsets {
            pairs.push(("$BEGINDATA".into(), num(data_begin)));
            pairs.push(("$ENDDATA".into(), num(data_end)));
        }
        pairs.push(("$BYTEORD".into(), self.byteord.into()));
        pairs.push(("$DATATYPE".into(), self.datatype.to_string()));
        pairs.push(("$MODE".into(), self.mode.into()));
        pairs.push(("$NEXTDATA".into(), num(self.next_data)));
        pairs.push(("$PAR".into(), self.columns.len().to_string()));
        match self.tot {
            None => pairs.push(("$TOT".into(), num(self.events() as u64))),
            Some(Some(t)) => pairs.push(("$TOT".into(), num(t))),
            Some(None) => {}
        }
        for (i, (name, col)) in self.columns.iter().enumerate() {
            let n = i + 1;
            pairs.push((format!("$P{n}B"), col.bits().to_string()));
            pairs.push((format!("$P{n}E"), "0,0".into()));
            pairs.push((format!("$P{n}N"), (*name).into()));
            pairs.push((format!("$P{n}R"), col.range()));
            if col.type_code() != self.datatype {
                pairs.push((format!("$P{n}DATATYPE"), col.type_code().to_string()));
            }
        }
        pairs.extend(self.extra.iter().cloned());

        let d = self.delimiter;
        let mut out = vec![d];
        let put = |s: &str, out: &mut Vec<u8>| {
            for &b in s.as_bytes() {
                out.push(b);
                if b == d && self.escape {
                    out.push(b);
                }
            }
        };
        for (i, (k, v)) in pairs.iter().enumerate() {
            put(k, &mut out);
            out.push(d);
            put(v, &mut out);
            if i + 1 < pairs.len() || self.final_delimiter {
                out.push(d);
            }
        }
        out
    }

    /// Serializes the file.
    pub fn build(&self) -> Vec<u8> {
        let data = self.data();
        // TEXT length does not depend on the offsets because they are padded.
        let text_len = self.text(0, 0).len() as u64;
        let text_begin = 58u64;
        let text_end = text_begin + text_len - 1;
        let data_begin = text_end + 1;
        let full_len = (data.len() + self.truncate) as u64;
        let mut data_end = if full_len == 0 {
            data_begin
        } else {
            data_begin + full_len - 1
        };
        if self.end_off_by_one {
            data_end += 1;
        }
        let text = self.text(data_begin, data_end);
        assert_eq!(text.len() as u64, text_len);

        let (hb, he) = if self.header_offsets {
            (data_begin, data_end)
        } else {
            (0, 0)
        };
        let mut out = format!(
            "{}    {text_begin:>8}{text_end:>8}{hb:>8}{he:>8}{:>8}{:>8}",
            self.version, 0, 0
        )
        .into_bytes();
        assert_eq!(out.len(), 58);
        out.extend_from_slice(&text);
        out.extend_from_slice(&data);
        out
    }

    /// Builds the file and opens it with default options.
    pub fn open(&self) -> FcsFile<Vec<u8>> {
        self.open_with(&ReadOptions::default())
    }

    pub fn open_with(&self, options: &ReadOptions) -> FcsFile<Vec<u8>> {
        FcsFile::from_source(self.build(), options).expect("synthetic file opens")
    }
}

/// A small deterministic generator, so tests need no random-number crate.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }

    pub fn f32s(&mut self, n: usize) -> Vec<f32> {
        (0..n)
            .map(|_| (self.next() % 2_000_000) as f32 / 7.0 - 100_000.0)
            .collect()
    }

    pub fn uints(&mut self, n: usize, max: u64) -> Vec<u64> {
        (0..n).map(|_| self.next() % (max + 1)).collect()
    }
}

/// Reads everything a file offers. Used by the robustness test and mirrored
/// by the fuzz target: nothing in here may panic, whatever the input.
pub fn exercise(bytes: &[u8]) {
    let mut options = ReadOptions::default();
    options.inline_value_limit = 16;
    options.integer_mask = flowgo_fcs::IntegerMask::Standard;
    for options in [ReadOptions::default(), options] {
        let mut offset = 0u64;
        // Follow $NEXTDATA, but not forever.
        for _ in 0..4 {
            let Ok(file) = FcsFile::from_source_at(bytes, offset, &options) else {
                break;
            };
            for k in file.keywords().iter() {
                let _ = file.keyword_value(k);
            }
            let _ = file.keyword("$CYT");
            let _ = file.parameter_keyword(0, "V");
            let mut reader = file.events();
            let mut narrow = Vec::<f32>::new();
            let mut wide = Vec::<f64>::new();
            while let Ok(Some(block)) = reader.next_block() {
                for p in 0..file.parameters().len() {
                    narrow.clear();
                    wide.clear();
                    let _ = block.column(p, &mut narrow);
                    let _ = block.column(p, &mut wide);
                }
                let _ = block.value(block.len().saturating_sub(1), 0);
            }
            for p in file.parameters() {
                let _ = flowgo_fcs::scale::ChannelScale::standard(p).apply(1.0);
            }
            match file.next_dataset_offset() {
                Some(next) if next > offset => offset = next,
                _ => break,
            }
        }
    }
}

/// Small valid files covering each dialect, used as starting points by the
/// robustness test and as the fuzzer's seed corpus.
pub fn seeds() -> Vec<Vec<u8>> {
    let mut rng = Rng(99);
    let mut seeds = vec![
        Spec {
            columns: vec![
                ("FSC-A", Col::F32(rng.f32s(40))),
                ("SSC-A", Col::F32(rng.f32s(40))),
            ],
            extra: vec![("NOTE".into(), "a/b".into()), ("BLOB".into(), "x".repeat(3000))],
            ..Spec::default()
        }
        .build(),
        Spec {
            version: "FCS3.2",
            delimiter: b'\r',
            columns: vec![
                ("A", Col::F32(rng.f32s(30))),
                (
                    "B",
                    Col::UInt {
                        bits: 32,
                        range: "4294967296".into(),
                        values: rng.uints(30, 1 << 31),
                    },
                ),
                ("C", Col::F64((0..30).map(f64::from).collect())),
            ],
            ..Spec::default()
        }
        .build(),
        Spec {
            version: "FCS2.0",
            byteord: "2,1",
            datatype: 'I',
            text_offsets: false,
            columns: vec![
                (
                    "x",
                    Col::UInt {
                        bits: 16,
                        range: "1024".into(),
                        values: rng.uints(50, 1023),
                    },
                ),
                (
                    "y",
                    Col::UInt {
                        bits: 8,
                        range: "256".into(),
                        values: rng.uints(50, 255),
                    },
                ),
            ],
            ..Spec::default()
        }
        .build(),
        Spec {
            version: "FCS2.0",
            datatype: 'A',
            escape: false,
            columns: vec![(
                "x",
                Col::Ascii {
                    width: 4,
                    values: rng.uints(20, 9999),
                },
            )],
            extra: vec![("EMPTY".into(), String::new())],
            ..Spec::default()
        }
        .build(),
    ];
    // Two data sets in one file.
    let mut first = Spec {
        header_offsets: false,
        zero_pad: true,
        columns: vec![("a", Col::F32(rng.f32s(8)))],
        ..Spec::default()
    };
    first.next_data = first.build().len() as u64;
    let mut two = first.build();
    two.extend_from_slice(&seeds[0]);
    seeds.push(two);
    // A real file with supplemental TEXT, cut down to stay fast.
    let real = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/public/cyflow_cube8_fcs3.0_int16.fcs");
    seeds.push(std::fs::read(real).expect("fixture"));
    seeds
}
