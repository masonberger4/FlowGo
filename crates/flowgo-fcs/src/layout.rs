//! How one event is laid out in the DATA segment, and how to decode it.

use crate::error::FcsError;

/// How a parameter's values are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DataType {
    /// Unsigned binary integer (`I`).
    Integer,
    /// 32-bit IEEE floating point (`F`).
    Float,
    /// 64-bit IEEE floating point (`D`).
    Double,
    /// Fixed-width ASCII digits (`A`), found only in very old files.
    Ascii,
}

impl DataType {
    /// The one-letter code used by `$DATATYPE` and `$PnDATATYPE`.
    pub fn code(self) -> char {
        match self {
            DataType::Integer => 'I',
            DataType::Float => 'F',
            DataType::Double => 'D',
            DataType::Ascii => 'A',
        }
    }

    pub(crate) fn parse(value: &str) -> Option<DataType> {
        match value.trim().as_bytes() {
            [b'I' | b'i'] => Some(DataType::Integer),
            [b'F' | b'f'] => Some(DataType::Float),
            [b'D' | b'd'] => Some(DataType::Double),
            [b'A' | b'a'] => Some(DataType::Ascii),
            _ => None,
        }
    }
}

/// Which high bits of a stored integer are cleared before use.
///
/// The standard says that when `$PnR` needs fewer bits than `$PnB` provides,
/// the unused high bits must be ignored, rounding `$PnR` up to a power of two.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IntegerMask {
    /// Mask only when `$PnR` is an exact power of two (1024, 262144, …).
    ///
    /// This is the default. It handles the classic case of 10-bit data in
    /// 16-bit storage, and leaves alone files whose values exceed an odd
    /// `$PnR`, such as Bio-Rad ZE5 timer words above `$PnR = 2147483647`.
    #[default]
    PowerOfTwoRange,
    /// Mask to the next power of two at or above `$PnR`, as the standard
    /// words it. The open readers FlowIO, fcsparser and flowCore do this.
    Standard,
    /// Never mask.
    Off,
}

/// Byte order from `$BYTEORD`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ByteOrder {
    Little,
    Big,
    /// `order[i]` is the 0-based significance of the i-th stored byte.
    Mixed {
        order: [u8; 8],
        len: u8,
    },
}

impl ByteOrder {
    /// Parses a `$BYTEORD` value such as `1,2,3,4` or `4,3,2,1`.
    pub(crate) fn parse(value: &str) -> Option<ByteOrder> {
        let mut order = [0u8; 8];
        let mut len = 0usize;
        for part in value.split(',') {
            let n: u8 = part.trim().parse().ok()?;
            if n == 0 || n > 8 || len >= 8 {
                return None;
            }
            order[len] = n - 1;
            len += 1;
        }
        if len == 0 {
            return None;
        }
        let used = &order[..len];
        let mut seen = [false; 8];
        for &o in used {
            if usize::from(o) >= len || seen[usize::from(o)] {
                return None;
            }
            seen[usize::from(o)] = true;
        }
        if used.iter().enumerate().all(|(i, &o)| usize::from(o) == i) {
            Some(ByteOrder::Little)
        } else if used
            .iter()
            .enumerate()
            .all(|(i, &o)| usize::from(o) == len - 1 - i)
        {
            Some(ByteOrder::Big)
        } else {
            Some(ByteOrder::Mixed {
                order,
                len: len as u8,
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Codec {
    F32 { big: bool },
    F64 { big: bool },
    UInt { bytes: u8, big: bool, mask: u64 },
    UIntMixed { bytes: u8, order: [u8; 8], mask: u64 },
    Ascii,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Column {
    pub offset: usize,
    pub width: usize,
    pub codec: Codec,
}

/// The byte layout of one event.
#[derive(Clone, Debug, PartialEq)]
pub struct DataLayout {
    pub(crate) columns: Vec<Column>,
    pub(crate) row_bytes: usize,
}

/// Longest fixed-width ASCII field accepted.
pub(crate) const MAX_ASCII_WIDTH: u32 = 64;

/// Computes the mask for an integer parameter, or `u64::MAX` for none.
pub(crate) fn integer_mask(policy: IntegerMask, bits: u32, range: f64) -> u64 {
    let full = if bits >= 64 { u64::MAX } else { (1u64 << bits) - 1 };
    if policy == IntegerMask::Off || !range.is_finite() || range < 2.0 {
        return full;
    }
    let ceil = range.ceil();
    if ceil >= 18_446_744_073_709_551_616.0 {
        return full;
    }
    let r = ceil as u64;
    let needed = 64 - (r - 1).leading_zeros();
    let exact_power = r.is_power_of_two() && range.fract() == 0.0;
    if needed >= bits || (policy == IntegerMask::PowerOfTwoRange && !exact_power) {
        return full;
    }
    (1u64 << needed) - 1
}

impl DataLayout {
    pub(crate) fn new() -> DataLayout {
        DataLayout {
            columns: Vec::new(),
            row_bytes: 0,
        }
    }

    /// Appends a column and returns an error when the row size overflows.
    pub(crate) fn push(&mut self, width: usize, codec: Codec) -> Result<(), FcsError> {
        let offset = self.row_bytes;
        self.row_bytes = offset
            .checked_add(width)
            .ok_or_else(|| FcsError::BadData("event size overflows".into()))?;
        self.columns.push(Column { offset, width, codec });
        Ok(())
    }

    /// Bytes per event.
    pub fn event_bytes(&self) -> usize {
        self.row_bytes
    }

    /// Number of parameters per event.
    pub fn parameter_count(&self) -> usize {
        self.columns.len()
    }

    /// The largest value an integer parameter can decode to, which is its
    /// storage width after masking.
    ///
    /// `None` for floating point and ASCII parameters and for an index out of
    /// range. A caller can use it to pick a type that holds every value
    /// exactly: `f32` is exact up to 2^24, `f64` up to 2^53.
    pub fn integer_max(&self, param: usize) -> Option<u64> {
        match self.columns.get(param)?.codec {
            Codec::UInt { mask, .. } | Codec::UIntMixed { mask, .. } => Some(mask),
            Codec::F32 { .. } | Codec::F64 { .. } | Codec::Ascii => None,
        }
    }

    fn column(&self, param: usize) -> Result<&Column, FcsError> {
        self.columns
            .get(param)
            .ok_or_else(|| FcsError::OutOfRange(format!("parameter index {param} of {}", self.columns.len())))
    }

    /// Decodes one parameter from `raw`, a whole number of events, appending
    /// one value per event to `out`.
    pub(crate) fn decode_column<T: Sample>(
        &self,
        raw: &[u8],
        param: usize,
        out: &mut Vec<T>,
    ) -> Result<(), FcsError> {
        let col = *self.column(param)?;
        if self.row_bytes == 0 {
            return Ok(());
        }
        let (o, w) = (col.offset, col.width);
        let rows = raw.chunks_exact(self.row_bytes).map(|row| &row[o..o + w]);
        out.reserve(raw.len() / self.row_bytes);
        match col.codec {
            Codec::F32 { big: false } => out.extend(rows.map(|b| T::from_f32(f32::from_le_bytes(fixed(b))))),
            Codec::F32 { big: true } => out.extend(rows.map(|b| T::from_f32(f32::from_be_bytes(fixed(b))))),
            Codec::F64 { big: false } => out.extend(rows.map(|b| T::from_f64(f64::from_le_bytes(fixed(b))))),
            Codec::F64 { big: true } => out.extend(rows.map(|b| T::from_f64(f64::from_be_bytes(fixed(b))))),
            Codec::UInt {
                bytes: 4,
                big: false,
                mask,
            } => out.extend(rows.map(|b| T::from_u64(u64::from(u32::from_le_bytes(fixed(b))) & mask))),
            Codec::UInt {
                bytes: 2,
                big: false,
                mask,
            } => out.extend(rows.map(|b| T::from_u64(u64::from(u16::from_le_bytes(fixed(b))) & mask))),
            Codec::UInt { big, mask, .. } => out.extend(rows.map(|b| T::from_u64(uint(b, big) & mask))),
            Codec::UIntMixed { order, mask, .. } => {
                out.extend(rows.map(|b| T::from_u64(uint_mixed(b, &order) & mask)));
            }
            Codec::Ascii => {
                for b in rows {
                    out.push(T::from_f64(ascii(b)?));
                }
            }
        }
        Ok(())
    }

    /// Decodes a single value from one event's bytes.
    pub(crate) fn decode_value(&self, row: &[u8], param: usize) -> Result<f64, FcsError> {
        let col = self.column(param)?;
        let b = row
            .get(col.offset..col.offset + col.width)
            .ok_or_else(|| FcsError::OutOfRange("event is shorter than its layout".into()))?;
        Ok(match col.codec {
            Codec::F32 { big: false } => f64::from(f32::from_le_bytes(fixed(b))),
            Codec::F32 { big: true } => f64::from(f32::from_be_bytes(fixed(b))),
            Codec::F64 { big: false } => f64::from_le_bytes(fixed(b)),
            Codec::F64 { big: true } => f64::from_be_bytes(fixed(b)),
            Codec::UInt { big, mask, .. } => (uint(b, big) & mask) as f64,
            Codec::UIntMixed { order, mask, .. } => (uint_mixed(b, &order) & mask) as f64,
            Codec::Ascii => ascii(b)?,
        })
    }
}

/// Copies a slice of known length into an array. A wrong length cannot occur
/// because column widths are fixed when the layout is built; if it ever did,
/// the result is zeros and never a panic.
#[inline]
fn fixed<const N: usize>(b: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    if b.len() == N {
        out.copy_from_slice(b);
    }
    out
}

#[inline]
fn uint(b: &[u8], big: bool) -> u64 {
    let mut v = 0u64;
    if big {
        for &x in b {
            v = (v << 8) | u64::from(x);
        }
    } else {
        for &x in b.iter().rev() {
            v = (v << 8) | u64::from(x);
        }
    }
    v
}

#[inline]
fn uint_mixed(b: &[u8], order: &[u8; 8]) -> u64 {
    let mut v = 0u64;
    for (i, &x) in b.iter().enumerate().take(8) {
        v |= u64::from(x) << (8 * u32::from(order[i]));
    }
    v
}

fn ascii(b: &[u8]) -> Result<f64, FcsError> {
    let text = std::str::from_utf8(b).unwrap_or("");
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    if text.is_empty() {
        return Ok(0.0);
    }
    text.parse::<f64>().map_err(|_| {
        FcsError::BadData(format!(
            "ASCII value {:?} is not a number",
            String::from_utf8_lossy(b)
        ))
    })
}

/// A numeric type events can be decoded into.
pub trait Sample: Copy + private::Sealed {
    /// Converts from a stored 32-bit float.
    fn from_f32(v: f32) -> Self;
    /// Converts from a stored 64-bit float.
    fn from_f64(v: f64) -> Self;
    /// Converts from a stored unsigned integer.
    fn from_u64(v: u64) -> Self;
}

mod private {
    pub trait Sealed {}
    impl Sealed for f32 {}
    impl Sealed for f64 {}
}

impl Sample for f32 {
    #[inline]
    fn from_f32(v: f32) -> Self {
        v
    }
    #[inline]
    fn from_f64(v: f64) -> Self {
        v as f32
    }
    #[inline]
    fn from_u64(v: u64) -> Self {
        v as f32
    }
}

impl Sample for f64 {
    #[inline]
    fn from_f32(v: f32) -> Self {
        f64::from(v)
    }
    #[inline]
    fn from_f64(v: f64) -> Self {
        v
    }
    #[inline]
    fn from_u64(v: u64) -> Self {
        v as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_orders() {
        assert_eq!(ByteOrder::parse("1,2,3,4"), Some(ByteOrder::Little));
        assert_eq!(ByteOrder::parse("4,3,2,1"), Some(ByteOrder::Big));
        assert_eq!(ByteOrder::parse(" 2, 1 "), Some(ByteOrder::Big));
        assert_eq!(ByteOrder::parse("1"), Some(ByteOrder::Little));
        assert!(matches!(
            ByteOrder::parse("3,4,1,2"),
            Some(ByteOrder::Mixed { len: 4, .. })
        ));
        assert_eq!(ByteOrder::parse("1,1"), None);
        assert_eq!(ByteOrder::parse("0,1"), None);
        assert_eq!(ByteOrder::parse("1,2,9"), None);
        assert_eq!(ByteOrder::parse(""), None);
    }

    #[test]
    fn masks() {
        use IntegerMask::*;
        assert_eq!(integer_mask(PowerOfTwoRange, 16, 1024.0), 0x3FF);
        assert_eq!(integer_mask(Standard, 16, 1024.0), 0x3FF);
        assert_eq!(integer_mask(Off, 16, 1024.0), 0xFFFF);
        // An odd range: the standard rounds up, the default leaves it alone.
        assert_eq!(integer_mask(Standard, 32, 2_147_483_647.0), 0x7FFF_FFFF);
        assert_eq!(integer_mask(PowerOfTwoRange, 32, 2_147_483_647.0), 0xFFFF_FFFF);
        assert_eq!(integer_mask(Standard, 16, 1000.0), 0x3FF);
        // Range fills or exceeds the storage.
        assert_eq!(integer_mask(Standard, 16, 65536.0), 0xFFFF);
        assert_eq!(integer_mask(Standard, 32, 4_294_967_296.0), 0xFFFF_FFFF);
        assert_eq!(integer_mask(Standard, 64, 1.9e19), u64::MAX);
        // Degenerate ranges never wipe the data.
        assert_eq!(integer_mask(Standard, 8, 0.0), 0xFF);
        assert_eq!(integer_mask(Standard, 8, 1.0), 0xFF);
        assert_eq!(integer_mask(Standard, 8, f64::NAN), 0xFF);
    }

    #[test]
    fn integer_max_is_the_mask_and_only_integers_have_one() {
        let mut layout = DataLayout::new();
        let uint = |bytes, mask| Codec::UInt {
            bytes,
            big: false,
            mask,
        };
        layout.push(2, uint(2, 0x3FF)).unwrap();
        layout.push(4, uint(4, 0xFFFF_FFFF)).unwrap();
        layout.push(4, Codec::F32 { big: false }).unwrap();
        layout.push(8, Codec::F64 { big: true }).unwrap();
        layout.push(8, Codec::Ascii).unwrap();
        let order = [2, 1, 0, 3, 0, 0, 0, 0];
        layout
            .push(
                4,
                Codec::UIntMixed {
                    bytes: 4,
                    order,
                    mask: 0xFFFF,
                },
            )
            .unwrap();
        let found: Vec<Option<u64>> = (0..7).map(|p| layout.integer_max(p)).collect();
        assert_eq!(
            found,
            [
                Some(0x3FF),
                Some(0xFFFF_FFFF),
                None,
                None,
                None,
                Some(0xFFFF),
                None
            ]
        );
    }

    #[test]
    fn decodes_mixed_row() {
        let mut layout = DataLayout::new();
        layout.push(4, Codec::F32 { big: false }).expect("push");
        layout
            .push(
                4,
                Codec::UInt {
                    bytes: 4,
                    big: false,
                    mask: u64::MAX,
                },
            )
            .expect("push");
        layout
            .push(
                2,
                Codec::UInt {
                    bytes: 2,
                    big: true,
                    mask: 0x3FF,
                },
            )
            .expect("push");
        layout.push(8, Codec::F64 { big: true }).expect("push");
        layout
            .push(
                3,
                Codec::UInt {
                    bytes: 3,
                    big: false,
                    mask: u64::MAX,
                },
            )
            .expect("push");
        let mut raw = Vec::new();
        for i in 0..3u32 {
            raw.extend_from_slice(&(-1.5f32 * i as f32).to_le_bytes());
            raw.extend_from_slice(&(4_000_000_000u32 + i).to_le_bytes());
            raw.extend_from_slice(&(0xFC00u16 | (i as u16 + 7)).to_be_bytes());
            raw.extend_from_slice(&(1e300 * f64::from(i)).to_be_bytes());
            raw.extend_from_slice(&[i as u8, 2, 1]);
        }
        assert_eq!(layout.event_bytes(), 21);
        let col = |p: usize| {
            let mut v = Vec::<f64>::new();
            layout.decode_column(&raw, p, &mut v).expect("decode");
            v
        };
        assert_eq!(col(0), vec![0.0, -1.5, -3.0]);
        assert_eq!(col(1), vec![4_000_000_000.0, 4_000_000_001.0, 4_000_000_002.0]);
        assert_eq!(col(2), vec![7.0, 8.0, 9.0]);
        assert_eq!(col(3), vec![0.0, 1e300, 2e300]);
        assert_eq!(col(4), vec![66048.0, 66049.0, 66050.0]);
        assert_eq!(
            layout.decode_value(&raw[21..42], 1).expect("value"),
            4_000_000_001.0
        );
        let mut narrow = Vec::<f32>::new();
        layout.decode_column(&raw, 0, &mut narrow).expect("decode");
        assert_eq!(narrow, vec![0.0, -1.5, -3.0]);
        assert!(layout.decode_column(&raw, 5, &mut narrow).is_err());
    }

    #[test]
    fn mixed_byte_order_and_ascii() {
        let Some(ByteOrder::Mixed { order, .. }) = ByteOrder::parse("3,4,1,2") else {
            panic!("expected mixed order");
        };
        // Stored bytes carry significance 2,3,0,1.
        assert_eq!(uint_mixed(&[0x33, 0x44, 0x11, 0x22], &order), 0x4433_2211);
        assert_eq!(ascii(b"  123").expect("number"), 123.0);
        assert_eq!(ascii(b"     ").expect("blank"), 0.0);
        assert!(ascii(b"12x").is_err());
    }
}
