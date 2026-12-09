//! Writes synthetic FCS files, so a benchmark of any size can run without
//! lab data.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

/// How the values of a synthetic file are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage {
    /// 32-bit floats, as a BD FACSDiscover A8 writes them.
    Float32,
    /// 32-bit unsigned integers that use the whole width, as a Bio-Rad ZE5
    /// writes them.
    UInt32,
}

/// A small, fast, repeatable random number generator (xorshift64*).
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    /// A generator that repeats the same sequence for the same seed.
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

/// Writes one little-endian FCS 3.1 file of `events` events and `params`
/// parameters, filled with repeatable pseudo-random values.
///
/// `seed` also goes into a keyword, so files with different seeds are
/// different data sets even when their first and last events agree.
pub fn write_fcs(path: &Path, events: u64, params: usize, storage: Storage, seed: u64) -> io::Result<()> {
    let (datatype, range) = match storage {
        Storage::Float32 => ('F', "16777216"),
        Storage::UInt32 => ('I', "4294967296"),
    };
    let mut text = String::from("/$BEGINANALYSIS/0/$ENDANALYSIS/0/$BEGINSTEXT/0/$ENDSTEXT/0");
    text += "/$BEGINDATA/@@@@@@@@@@@BEGIN@/$ENDDATA/@@@@@@@@@@@@@END@";
    text += &format!("/$BYTEORD/1,2,3,4/$DATATYPE/{datatype}/$MODE/L/$NEXTDATA/0");
    text += &format!("/$PAR/{params}/$TOT/{events}/$CYT/FlowGo synthetic/FLOWGO SEED/{seed}");
    for n in 1..=params {
        text += &format!("/$P{n}B/32/$P{n}E/0,0/$P{n}N/P{n}/$P{n}R/{range}");
    }
    text.push('/');

    let text_begin = 58u64;
    let data_begin = text_begin + text.len() as u64;
    let data_bytes = events
        .checked_mul(4 * params as u64)
        .ok_or_else(|| io::Error::other("the file would be too large"))?;
    // An empty DATA segment is written as offsets of zero.
    let data_end = if data_bytes == 0 {
        0
    } else {
        data_begin + data_bytes - 1
    };
    let data_begin = if data_bytes == 0 { 0 } else { data_begin };
    let text = text
        .replace("@@@@@@@@@@@BEGIN@", &format!("{data_begin:017}"))
        .replace("@@@@@@@@@@@@@END@", &format!("{data_end:017}"));
    // Offsets that do not fit the header's 8 digits are written as zero
    // there and read from TEXT.
    let fits = data_end <= 99_999_999;
    let header = format!(
        "FCS3.1    {text_begin:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        text_begin + text.len() as u64 - 1,
        if fits { data_begin } else { 0 },
        if fits { data_end } else { 0 },
        0,
        0
    );

    let mut out = BufWriter::with_capacity(1 << 20, File::create(path)?);
    out.write_all(header.as_bytes())?;
    out.write_all(text.as_bytes())?;
    let mut rng = Rng::new(seed);
    for _ in 0..events {
        for param in 0..params {
            let random = rng.next_u64();
            let bytes = match storage {
                // Whole numbers below 2^24 on a different scale per
                // parameter, so columns differ and every value is exact.
                Storage::Float32 => ((random >> (40 + param % 8)) as f32).to_le_bytes(),
                Storage::UInt32 => ((random >> 32) as u32).to_le_bytes(),
            };
            out.write_all(&bytes)?;
        }
    }
    out.into_inner().map_err(|e| e.into_error())?.sync_all()
}
