//! A text digest of an FCS file, used to compare this reader with open
//! reference readers. `tools/reference/fcs_digest.py` produces the same text
//! from FlowIO, so the two outputs can be compared line by line.
//!
//! Format, one item per line:
//!
//! ```text
//! version FCS3.1
//! delimiter 42
//! keywords 159
//! text_sha256 <hex>
//! par 16
//! tot 6417
//! param 1 I 32 <hex> FS00-A
//! ```
//!
//! `text_sha256` covers every keyword and value after the normalization FlowIO
//! applies (names lower-cased, `$` removed, last duplicate wins) and with
//! non-ASCII characters dropped. Each `param` line carries the SHA-256 of the
//! whole column as little-endian `f64`, so every value of every event counts.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use flowgo_fcs::{FcsError, FcsFile, ReadAt};
use sha2::{Digest, Sha256};

fn ascii(text: &str, lower: bool) -> String {
    text.chars()
        .filter(|c| (' '..='~').contains(c) && *c != '$')
        .map(|c| if lower { c.to_ascii_lowercase() } else { c })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Builds the digest text for an open file.
pub fn digest<S: ReadAt>(file: &FcsFile<S>) -> Result<String, FcsError> {
    let mut out = String::new();
    let _ = writeln!(out, "version {}", file.version());
    let _ = writeln!(out, "delimiter {}", file.keywords().delimiter());

    let mut map = BTreeMap::new();
    for k in file.keywords().iter() {
        let value = file.keyword_value(k)?;
        map.insert(ascii(k.key, true), ascii(&value, false));
    }
    let mut hasher = Sha256::new();
    for (k, v) in &map {
        hasher.update(k.as_bytes());
        hasher.update([0u8]);
        hasher.update(v.as_bytes());
        hasher.update([1u8]);
    }
    let _ = writeln!(out, "keywords {}", map.len());
    let _ = writeln!(out, "text_sha256 {}", hex(&hasher.finalize()));
    let _ = writeln!(out, "par {}", file.parameters().len());
    let _ = writeln!(out, "tot {}", file.event_count());

    let mut hashers: Vec<Sha256> = file.parameters().iter().map(|_| Sha256::new()).collect();
    let mut reader = file.events();
    let mut column = Vec::<f64>::new();
    let mut bytes = Vec::<u8>::new();
    while let Some(block) = reader.next_block()? {
        for (p, hasher) in hashers.iter_mut().enumerate() {
            column.clear();
            block.column(p, &mut column)?;
            bytes.clear();
            bytes.extend(column.iter().flat_map(|v| v.to_le_bytes()));
            hasher.update(&bytes);
        }
    }
    for (p, hasher) in file.parameters().iter().zip(hashers) {
        let _ = writeln!(
            out,
            "param {} {} {} {} {}",
            p.number,
            p.data_type.code(),
            p.bits,
            hex(&hasher.finalize()),
            ascii(&p.name, false)
        );
    }
    Ok(out)
}
