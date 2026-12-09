//! Identifying an FCS data set by its content.

use std::fmt;

use flowgo_fcs::{FcsFile, ReadAt};
use sha2::{Digest, Sha256};

use crate::error::CacheError;

/// Bytes of event data hashed from each end of the DATA segment.
const SAMPLE_BYTES: usize = 64 << 10;

/// The identity of one FCS data set, computed from its content.
///
/// The cache files a data set's columns under this id, so the cache keeps
/// working when the FCS file is moved or renamed, two copies of a file share
/// one set of columns, and a file that changes gets new columns.
///
/// The id covers the file's size, its keywords, how each parameter is decoded
/// and the first and last 64 KiB of its events. It costs two short reads on
/// top of what opening the file already read.
///
/// It does not cover the events in between. Instruments and analysis programs
/// write an FCS file once, with its acquisition times in the keywords, so two
/// different data sets do not share an id in practice. A program that
/// rewrites event values in the middle of a file and leaves every keyword
/// and the file size as they were would not be noticed; delete the cache
/// after using such a tool.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceId([u8; 16]);

impl SourceId {
    /// Computes the id of an open data set.
    pub fn of<S: ReadAt>(file: &FcsFile<S>) -> Result<SourceId, CacheError> {
        fn field(h: &mut Sha256, bytes: &[u8]) {
            h.update((bytes.len() as u64).to_le_bytes());
            h.update(bytes);
        }

        let mut h = Sha256::new();
        field(&mut h, b"flowgo source id 1");
        h.update(file.file_size().to_le_bytes());
        h.update(file.dataset_offset().to_le_bytes());
        h.update(file.event_count().to_le_bytes());
        field(&mut h, file.version().to_string().as_bytes());

        // How values are decoded: the same bytes read with another integer
        // mask are different values, so they must not share columns.
        let layout = file.layout();
        h.update((layout.event_bytes() as u64).to_le_bytes());
        for (index, p) in file.parameters().iter().enumerate() {
            field(&mut h, p.name.as_bytes());
            h.update([p.data_type.code() as u8]);
            h.update(p.bits.to_le_bytes());
            h.update(layout.integer_max(index).unwrap_or(0).to_le_bytes());
        }

        // Keywords. Values the reader left on disk are covered by their
        // location and length, which costs no read.
        let keywords = file.keywords();
        h.update((keywords.len() as u64).to_le_bytes());
        for keyword in keywords.iter() {
            field(&mut h, keyword.key.as_bytes());
            match keyword.inline_value() {
                Some(value) => field(&mut h, value.as_bytes()),
                None => h.update(keyword.stored_len().to_le_bytes()),
            }
        }

        // The events at both ends of DATA.
        let events = file.event_count();
        let per_sample = (SAMPLE_BYTES / layout.event_bytes().max(1)).max(1);
        let head = events.min(per_sample as u64);
        let tail = head.min(events - head);
        for range in [0..head, events - tail..events] {
            let mut reader = file.events_in(range, per_sample)?;
            while let Some(block) = reader.next_block()? {
                field(&mut h, block.raw());
            }
        }

        let digest = h.finalize();
        let mut id = [0u8; 16];
        id.copy_from_slice(&digest[..16]);
        Ok(SourceId(id))
    }

    /// An id from 16 bytes, for data that does not come from an FCS file.
    pub fn from_bytes(bytes: [u8; 16]) -> SourceId {
        SourceId(bytes)
    }

    /// The 16 bytes of the id.
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    /// The id as 32 lowercase hex digits, which is its folder name.
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Parses 32 hex digits.
    pub fn from_hex(text: &str) -> Option<SourceId> {
        if text.len() != 32 || !text.is_ascii() {
            return None;
        }
        let mut id = [0u8; 16];
        for (i, byte) in id.iter_mut().enumerate() {
            *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(SourceId(id))
    }
}

impl fmt::Debug for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SourceId({})", self.to_hex())
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let id = SourceId::from_bytes([0xab; 16]);
        assert_eq!(id.to_hex().len(), 32);
        assert_eq!(SourceId::from_hex(&id.to_hex()), Some(id));
        assert_eq!(SourceId::from_hex("abc"), None);
        assert_eq!(SourceId::from_hex(&"zz".repeat(16)), None);
        assert_eq!(SourceId::from_hex(&"é".repeat(16)), None);
    }
}
