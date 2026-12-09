//! The pack file: a set of columns for one data set.
//!
//! ```text
//! offset  size  field
//!      0     8  magic "FGOPACK\n"
//!      8     4  format version (1)
//!     12     4  number of columns, n
//!     16    16  source id
//!     32     8  events per column
//!     40     8  length of the whole file in bytes
//!     48     8  zero
//!     56     8  FNV-1a hash of bytes 0..56 and of the directory
//!     64  40*n  directory, one entry per column:
//!                 0  4  kind: 0 parameter of the FCS file, 1 derived
//!                 4  4  value type: 1 f32, 2 f64
//!                 8 16  parameter index or derived id
//!                24  8  offset of the column's values in the file
//!                32  8  length of the values in bytes
//!      …        the columns, each starting on a multiple of 8 bytes
//! ```
//!
//! All integers and values are little-endian. A pack is written once and
//! never changed.

use std::fs::File;
use std::path::Path;

use flowgo_fcs::ReadAt;

use crate::error::CacheError;
use crate::source::SourceId;

#[cfg(target_endian = "big")]
compile_error!(
    "flowgo-cache stores little-endian values and maps them directly; it needs a little-endian target"
);

const MAGIC: &[u8; 8] = b"FGOPACK\n";
const VERSION: u32 = 1;
pub(crate) const HEADER_BYTES: usize = 64;
pub(crate) const ENTRY_BYTES: usize = 40;
/// More columns than any data set has, to bound what a damaged header can
/// make the cache read.
pub(crate) const MAX_COLUMNS: usize = 1 << 16;

/// The type a column's values are stored as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValueType {
    /// 32-bit floats. Exact for 32-bit float data and for integers up to 2^24.
    F32,
    /// 64-bit floats. Exact for every float and for integers up to 2^53.
    F64,
}

impl ValueType {
    /// Bytes per value.
    pub fn width(self) -> usize {
        match self {
            ValueType::F32 => 4,
            ValueType::F64 => 8,
        }
    }

    fn code(self) -> u32 {
        match self {
            ValueType::F32 => 1,
            ValueType::F64 => 2,
        }
    }

    fn from_code(code: u32) -> Option<ValueType> {
        match code {
            1 => Some(ValueType::F32),
            2 => Some(ValueType::F64),
            _ => None,
        }
    }
}

/// Which column of a data set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColumnKey {
    /// A parameter of the FCS file, by its 0-based position.
    Parameter(u32),
    /// A column computed from the file's parameters, such as an unmixed
    /// parameter. The id must change whenever the computation changes, for
    /// example by hashing the unmixing matrix together with the output name.
    /// The old column is then simply never asked for again and ages out.
    Derived(u128),
}

impl ColumnKey {
    fn parts(self) -> (u32, u128) {
        match self {
            ColumnKey::Parameter(index) => (0, u128::from(index)),
            ColumnKey::Derived(id) => (1, id),
        }
    }

    fn from_parts(kind: u32, id: u128) -> Option<ColumnKey> {
        match kind {
            0 => u32::try_from(id).ok().map(ColumnKey::Parameter),
            1 => Some(ColumnKey::Derived(id)),
            _ => None,
        }
    }
}

/// One column of a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColumnMeta {
    pub key: ColumnKey,
    pub value_type: ValueType,
    /// Offset of the first value in the file.
    pub offset: u64,
}

/// The header and directory of a pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PackDir {
    pub source: SourceId,
    pub events: u64,
    pub file_len: u64,
    pub columns: Vec<ColumnMeta>,
}

fn fnv1a(seed: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(seed, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

const FNV_SEED: u64 = 0xcbf2_9ce4_8422_2325;

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut b = [0u8; 4];
    b.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(b)
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(b)
}

fn u128_at(bytes: &[u8], at: usize) -> u128 {
    let mut b = [0u8; 16];
    b.copy_from_slice(&bytes[at..at + 16]);
    u128::from_le_bytes(b)
}

impl PackDir {
    /// Lays out a pack for `columns` of `events` values each. Returns `None`
    /// when the sizes overflow or there are too many columns.
    pub fn plan(source: SourceId, events: u64, columns: &[(ColumnKey, ValueType)]) -> Option<PackDir> {
        if columns.len() > MAX_COLUMNS {
            return None;
        }
        let mut at = (HEADER_BYTES + ENTRY_BYTES * columns.len()) as u64;
        let mut metas = Vec::with_capacity(columns.len());
        for &(key, value_type) in columns {
            at = at.checked_next_multiple_of(8)?;
            metas.push(ColumnMeta {
                key,
                value_type,
                offset: at,
            });
            at = at.checked_add(events.checked_mul(value_type.width() as u64)?)?;
        }
        Some(PackDir {
            source,
            events,
            file_len: at,
            columns: metas,
        })
    }

    /// The header and directory as they are written at the start of the file.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_BYTES + ENTRY_BYTES * self.columns.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(self.columns.len() as u32).to_le_bytes());
        out.extend_from_slice(self.source.as_bytes());
        out.extend_from_slice(&self.events.to_le_bytes());
        out.extend_from_slice(&self.file_len.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        for column in &self.columns {
            let (kind, id) = column.key.parts();
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&column.value_type.code().to_le_bytes());
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&column.offset.to_le_bytes());
            out.extend_from_slice(&(self.events * column.value_type.width() as u64).to_le_bytes());
        }
        let hash = fnv1a(fnv1a(FNV_SEED, &out[..56]), &out[HEADER_BYTES..]);
        out[56..64].copy_from_slice(&hash.to_le_bytes());
        out
    }

    /// Reads and checks the header and directory of the pack at `path`.
    pub fn read(path: &Path) -> Result<PackDir, CacheError> {
        let file = File::open(path).map_err(|e| CacheError::io(path, e))?;
        let actual_len = file.metadata().map_err(|e| CacheError::io(path, e))?.len();
        let bad = |reason: &str| CacheError::corrupt(path, reason);
        if actual_len < HEADER_BYTES as u64 {
            return Err(bad("shorter than a header"));
        }
        let mut header = [0u8; HEADER_BYTES];
        ReadAt::read_exact_at(&file, 0, &mut header).map_err(|e| CacheError::io(path, e))?;
        if &header[..8] != MAGIC {
            return Err(bad("not a pack file"));
        }
        if u32_at(&header, 8) != VERSION {
            return Err(bad("written by another version of the cache"));
        }
        let count = u32_at(&header, 12) as usize;
        let directory_len = ENTRY_BYTES * count.min(MAX_COLUMNS);
        if count > MAX_COLUMNS || actual_len < (HEADER_BYTES + directory_len) as u64 {
            return Err(bad("column directory does not fit in the file"));
        }
        let mut directory = vec![0u8; directory_len];
        ReadAt::read_exact_at(&file, HEADER_BYTES as u64, &mut directory)
            .map_err(|e| CacheError::io(path, e))?;
        if fnv1a(fnv1a(FNV_SEED, &header[..56]), &directory) != u64_at(&header, 56) {
            return Err(bad("header checksum does not match"));
        }

        let mut source = [0u8; 16];
        source.copy_from_slice(&header[16..32]);
        let events = u64_at(&header, 32);
        let file_len = u64_at(&header, 40);
        if file_len != actual_len {
            return Err(bad("file length differs from the length in its header"));
        }
        let mut columns = Vec::with_capacity(count);
        for entry in directory.chunks_exact(ENTRY_BYTES) {
            let key = ColumnKey::from_parts(u32_at(entry, 0), u128_at(entry, 8))
                .ok_or_else(|| bad("unknown column kind"))?;
            let value_type =
                ValueType::from_code(u32_at(entry, 4)).ok_or_else(|| bad("unknown value type"))?;
            let offset = u64_at(entry, 24);
            let bytes = u64_at(entry, 32);
            let fits = events.checked_mul(value_type.width() as u64) == Some(bytes)
                && offset % 8 == 0
                && offset >= (HEADER_BYTES + directory_len) as u64
                && offset.checked_add(bytes).is_some_and(|end| end <= file_len);
            if !fits {
                return Err(bad("column lies outside the file"));
            }
            columns.push(ColumnMeta {
                key,
                value_type,
                offset,
            });
        }
        Ok(PackDir {
            source: SourceId::from_bytes(source),
            events,
            file_len,
            columns,
        })
    }

    /// The column stored for `key`, if this pack has it.
    pub fn find(&self, key: ColumnKey) -> Option<&ColumnMeta> {
        self.columns.iter().find(|c| c.key == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> PackDir {
        PackDir::plan(
            SourceId::from_bytes([7; 16]),
            5,
            &[
                (ColumnKey::Parameter(3), ValueType::F32),
                (ColumnKey::Derived(u128::MAX - 1), ValueType::F64),
                (ColumnKey::Parameter(0), ValueType::F32),
            ],
        )
        .unwrap()
    }

    #[test]
    fn columns_start_on_multiples_of_eight_and_do_not_overlap() {
        let dir = plan();
        let offsets: Vec<u64> = dir.columns.iter().map(|c| c.offset).collect();
        assert_eq!(offsets, [184, 208, 248]);
        assert_eq!(dir.file_len, 268);
        assert!(dir.find(ColumnKey::Parameter(0)).is_some());
        assert!(dir.find(ColumnKey::Parameter(1)).is_none());
    }

    #[test]
    fn a_plan_that_overflows_is_refused() {
        let id = SourceId::from_bytes([0; 16]);
        assert!(PackDir::plan(id, u64::MAX / 4, &[(ColumnKey::Parameter(0), ValueType::F64)]).is_none());
        assert!(PackDir::plan(id, 0, &[]).is_some());
    }

    #[test]
    fn the_header_round_trips_and_damage_is_noticed() {
        let dir = plan();
        let folder = crate::test_dir("format");
        let path = folder.join("pack");
        let mut bytes = dir.to_bytes();
        bytes.resize(dir.file_len as usize, 0);
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(PackDir::read(&path).unwrap(), dir);

        let reason = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            match PackDir::read(&path) {
                Err(CacheError::Corrupt { reason, .. }) => reason,
                other => panic!("expected a damaged file, got {other:?}"),
            }
        };
        // Cut short.
        assert!(reason(&bytes[..bytes.len() - 1]).contains("length"));
        assert!(reason(&bytes[..10]).contains("shorter"));
        // Every single flipped byte in the header or directory is noticed.
        for at in 0..HEADER_BYTES + ENTRY_BYTES * 3 {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0x40;
            reason(&damaged);
        }
        // A header from the future.
        let mut newer = bytes.clone();
        newer[8] = 2;
        assert!(reason(&newer).contains("version"));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
