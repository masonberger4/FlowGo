//! The TIFF structure: the header, the list of pages and their tags.
//!
//! Only what a cell image needs is read: classic (not Big) TIFF in either
//! byte order, with one uncompressed gray sample per pixel stored in strips.
//! Anything else is reported as [`ImageError::Unsupported`]. Every offset and
//! length taken from the file is checked against the file's size before it is
//! used, so a damaged file costs an error and never a large allocation.

use std::io::{Read, Seek, SeekFrom};

use crate::error::ImageError;
use crate::{Channel, MAX_CHANNELS, MAX_PIXELS, PixelType, Resolution, ResolutionUnit};

/// The longest channel name read from a file, in bytes.
const MAX_NAME_BYTES: u64 = 4096;

const TAG_IMAGE_WIDTH: u16 = 256;
const TAG_IMAGE_LENGTH: u16 = 257;
const TAG_BITS_PER_SAMPLE: u16 = 258;
const TAG_COMPRESSION: u16 = 259;
const TAG_STRIP_OFFSETS: u16 = 273;
const TAG_SAMPLES_PER_PIXEL: u16 = 277;
const TAG_ROWS_PER_STRIP: u16 = 278;
const TAG_STRIP_BYTE_COUNTS: u16 = 279;
const TAG_X_RESOLUTION: u16 = 282;
const TAG_Y_RESOLUTION: u16 = 283;
const TAG_PAGE_NAME: u16 = 285;
const TAG_RESOLUTION_UNIT: u16 = 296;
const TAG_TILE_WIDTH: u16 = 322;
const TAG_TILE_OFFSETS: u16 = 324;
const TAG_SAMPLE_FORMAT: u16 = 339;

const TYPE_BYTE: u16 = 1;
const TYPE_ASCII: u16 = 2;
const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_RATIONAL: u16 = 5;

/// The byte order of the file's numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ByteOrder {
    Little,
    Big,
}

impl ByteOrder {
    pub(crate) fn u16(self, bytes: [u8; 2]) -> u16 {
        match self {
            ByteOrder::Little => u16::from_le_bytes(bytes),
            ByteOrder::Big => u16::from_be_bytes(bytes),
        }
    }

    pub(crate) fn u32(self, bytes: [u8; 4]) -> u32 {
        match self {
            ByteOrder::Little => u32::from_le_bytes(bytes),
            ByteOrder::Big => u32::from_be_bytes(bytes),
        }
    }
}

/// Where one page's pixels are in the file.
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    /// Offset and length in bytes of each strip, top of the image first.
    /// Each lies inside the file and holds whole rows.
    pub(crate) strips: Vec<(u64, u64)>,
}

/// What opening a file finds: its byte order and its pages.
pub(crate) struct Parsed {
    pub(crate) order: ByteOrder,
    pub(crate) channels: Vec<Channel>,
    pub(crate) layouts: Vec<Layout>,
}

/// One tag of a page, as stored in the page's directory.
#[derive(Clone, Copy)]
struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    /// The value itself when it fits in four bytes, otherwise its offset.
    value: [u8; 4],
}

/// The file being read, with its size and byte order.
struct Source<'a, R> {
    reader: &'a mut R,
    len: u64,
    order: ByteOrder,
}

impl<R: Read + Seek> Source<'_, R> {
    /// Reads `len` bytes at `offset`, after checking that they are in the file.
    fn read_at(&mut self, offset: u64, len: u64, what: &str) -> Result<Vec<u8>, ImageError> {
        let end = offset.checked_add(len).filter(|&end| end <= self.len);
        if end.is_none() {
            return Err(ImageError::BadFile(format!(
                "{what} runs past the end of the file"
            )));
        }
        let size = usize::try_from(len)
            .map_err(|_| ImageError::LimitExceeded(format!("{what} is too large to read")))?;
        let mut bytes = vec![0u8; size];
        self.reader.seek(SeekFrom::Start(offset))?;
        self.reader.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    /// Reads one page directory: its entries and the offset of the next page.
    fn read_directory(&mut self, offset: u64) -> Result<(Vec<Entry>, u64), ImageError> {
        let head = self.read_at(offset, 2, "a page directory")?;
        let count = match head.as_slice() {
            [a, b] => u64::from(self.order.u16([*a, *b])),
            _ => 0,
        };
        let body = self.read_at(offset + 2, count * 12 + 4, "a page directory")?;
        let mut entries = Vec::new();
        let mut next = 0;
        for chunk in body.chunks(12) {
            match *chunk {
                [t0, t1, k0, k1, c0, c1, c2, c3, v0, v1, v2, v3] => entries.push(Entry {
                    tag: self.order.u16([t0, t1]),
                    kind: self.order.u16([k0, k1]),
                    count: self.order.u32([c0, c1, c2, c3]),
                    value: [v0, v1, v2, v3],
                }),
                [n0, n1, n2, n3] => next = u64::from(self.order.u32([n0, n1, n2, n3])),
                _ => {}
            }
        }
        Ok((entries, next))
    }

    /// The bytes of a tag's value, wherever they are stored. `unit` is the
    /// size of one value and `max_bytes` the most this tag may hold.
    fn value_bytes(&mut self, entry: &Entry, unit: u64, max_bytes: u64) -> Result<Vec<u8>, ImageError> {
        let total = unit * u64::from(entry.count);
        if total > max_bytes {
            return Err(ImageError::BadFile(format!(
                "tag {} holds {} values where at most {} are expected",
                entry.tag,
                entry.count,
                max_bytes / unit
            )));
        }
        match usize::try_from(total) {
            Ok(n) if n <= 4 => Ok(entry.value.iter().copied().take(n).collect()),
            _ => {
                let offset = u64::from(self.order.u32(entry.value));
                self.read_at(offset, total, &format!("the value of tag {}", entry.tag))
            }
        }
    }

    /// A tag's whole-number values. At most `max_count` are accepted.
    fn numbers(&mut self, entry: &Entry, max_count: u64) -> Result<Vec<u32>, ImageError> {
        let order = self.order;
        match entry.kind {
            TYPE_BYTE => Ok(self
                .value_bytes(entry, 1, max_count)?
                .into_iter()
                .map(u32::from)
                .collect()),
            TYPE_SHORT => Ok(self
                .value_bytes(entry, 2, max_count.saturating_mul(2))?
                .chunks_exact(2)
                .map(|c| u32::from(order.u16([c[0], c[1]])))
                .collect()),
            TYPE_LONG => Ok(self
                .value_bytes(entry, 4, max_count.saturating_mul(4))?
                .chunks_exact(4)
                .map(|c| order.u32([c[0], c[1], c[2], c[3]]))
                .collect()),
            kind => Err(ImageError::BadFile(format!(
                "tag {} has field type {kind} where a whole number is expected",
                entry.tag
            ))),
        }
    }

    /// A tag that holds exactly one whole number.
    fn number(&mut self, entry: &Entry) -> Result<u32, ImageError> {
        match self.numbers(entry, 1)?.as_slice() {
            [value] => Ok(*value),
            _ => Err(ImageError::BadFile(format!("tag {} holds no value", entry.tag))),
        }
    }

    /// A text tag, up to its first NUL. `None` when it is not readable text.
    fn text(&mut self, entry: &Entry) -> Option<String> {
        if entry.kind != TYPE_ASCII {
            return None;
        }
        let bytes = self.value_bytes(entry, 1, MAX_NAME_BYTES).ok()?;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(bytes.get(..end)?).into_owned())
    }

    /// A tag that holds one fraction. `None` when it is not a usable fraction.
    fn fraction(&mut self, entry: &Entry) -> Option<f64> {
        if entry.kind != TYPE_RATIONAL || entry.count != 1 {
            return None;
        }
        let order = self.order;
        match *self.value_bytes(entry, 8, 8).ok()?.as_slice() {
            [n0, n1, n2, n3, d0, d1, d2, d3] => {
                let denominator = order.u32([d0, d1, d2, d3]);
                (denominator != 0).then(|| f64::from(order.u32([n0, n1, n2, n3])) / f64::from(denominator))
            }
            _ => None,
        }
    }

    /// Turns one page's tags into its description and the place of its pixels.
    fn page(&mut self, entries: &[Entry]) -> Result<(Channel, Layout), ImageError> {
        let find = |tag: u16| entries.iter().find(|e| e.tag == tag);
        let required = |tag: u16, name: &str| {
            find(tag).ok_or_else(|| ImageError::BadFile(format!("a page has no {name} tag ({tag})")))
        };

        if find(TAG_TILE_WIDTH).is_some() || find(TAG_TILE_OFFSETS).is_some() {
            return Err(ImageError::Unsupported("pages stored as tiles".to_owned()));
        }
        let width = self.number(required(TAG_IMAGE_WIDTH, "ImageWidth")?)?;
        let height = self.number(required(TAG_IMAGE_LENGTH, "ImageLength")?)?;
        if width == 0 || height == 0 {
            return Err(ImageError::BadFile(format!(
                "a page is {width} by {height} pixels"
            )));
        }
        let pixels = u64::from(width) * u64::from(height);
        if pixels > MAX_PIXELS {
            return Err(ImageError::LimitExceeded(format!(
                "a page of {width} by {height} pixels is over the limit of {MAX_PIXELS} pixels"
            )));
        }

        let samples = match find(TAG_SAMPLES_PER_PIXEL) {
            Some(entry) => self.number(entry)?,
            None => 1,
        };
        if samples != 1 {
            return Err(ImageError::Unsupported(format!(
                "pages with {samples} samples per pixel; a cell image page holds one"
            )));
        }
        let compression = match find(TAG_COMPRESSION) {
            Some(entry) => self.number(entry)?,
            None => 1,
        };
        if compression != 1 {
            return Err(ImageError::Unsupported(format!(
                "compressed pages (TIFF compression {compression})"
            )));
        }
        let bits = match find(TAG_BITS_PER_SAMPLE) {
            Some(entry) => self.number(entry)?,
            None => 1,
        };
        let format = match find(TAG_SAMPLE_FORMAT) {
            Some(entry) => self.number(entry)?,
            None => 1,
        };
        let pixel_type = match (bits, format) {
            (8, 1) => PixelType::U8,
            (16, 1) => PixelType::U16,
            (32, 3) => PixelType::F32,
            _ => {
                return Err(ImageError::Unsupported(format!(
                    "pixels of {bits} bits with TIFF sample format {format}"
                )));
            }
        };

        let rows_per_strip = match find(TAG_ROWS_PER_STRIP) {
            Some(entry) => self.number(entry)?.min(height),
            None => height,
        };
        if rows_per_strip == 0 {
            return Err(ImageError::BadFile("a page has zero rows per strip".to_owned()));
        }
        let strip_count = u64::from(height.div_ceil(rows_per_strip));
        let offsets_entry = required(TAG_STRIP_OFFSETS, "StripOffsets")?;
        let offsets = self.numbers(offsets_entry, strip_count)?;
        let byte_counts = match find(TAG_STRIP_BYTE_COUNTS) {
            Some(entry) => Some(self.numbers(entry, strip_count)?),
            None => None,
        };
        let counts_match = byte_counts
            .as_ref()
            .is_none_or(|counts| counts.len() == offsets.len());
        if u64::try_from(offsets.len()).ok() != Some(strip_count) || !counts_match {
            return Err(ImageError::BadFile(format!(
                "a page of {height} rows in strips of {rows_per_strip} needs {strip_count} strips, \
                 and the file lists {}",
                offsets.len()
            )));
        }

        let row_bytes = u64::from(width) * pixel_type.bytes();
        let mut strips = Vec::with_capacity(offsets.len());
        let mut rows_left = height;
        for (index, &offset) in offsets.iter().enumerate() {
            let rows = rows_left.min(rows_per_strip);
            rows_left -= rows;
            let needed = u64::from(rows) * row_bytes;
            let stored = byte_counts.as_ref().and_then(|counts| counts.get(index).copied());
            if stored.is_some_and(|stored| u64::from(stored) < needed) {
                return Err(ImageError::BadFile(format!(
                    "strip {index} of a page holds too few bytes for its {rows} rows"
                )));
            }
            let offset = u64::from(offset);
            if offset.checked_add(needed).is_none_or(|end| end > self.len) {
                return Err(ImageError::BadFile(format!(
                    "strip {index} of a page runs past the end of the file"
                )));
            }
            strips.push((offset, needed));
        }

        let name = find(TAG_PAGE_NAME).and_then(|entry| self.text(entry));
        let resolution = match (find(TAG_X_RESOLUTION), find(TAG_Y_RESOLUTION)) {
            (Some(x), Some(y)) => match (self.fraction(x), self.fraction(y)) {
                (Some(x), Some(y)) => {
                    let unit = find(TAG_RESOLUTION_UNIT).and_then(|entry| self.number(entry).ok());
                    Some(Resolution {
                        x,
                        y,
                        unit: match unit {
                            Some(1) => ResolutionUnit::None,
                            Some(3) => ResolutionUnit::Centimeter,
                            // Inch is the TIFF default.
                            _ => ResolutionUnit::Inch,
                        },
                    })
                }
                _ => None,
            },
            _ => None,
        };

        Ok((
            Channel {
                name,
                width,
                height,
                pixel_type,
                resolution,
            },
            Layout { strips },
        ))
    }
}

/// Reads the header and every page directory. No pixel is read.
pub(crate) fn parse<R: Read + Seek>(reader: &mut R) -> Result<Parsed, ImageError> {
    let len = reader.seek(SeekFrom::End(0))?;
    if len < 8 {
        return Err(ImageError::NotTiff);
    }
    let mut header = [0u8; 8];
    reader.seek(SeekFrom::Start(0))?;
    reader.read_exact(&mut header)?;
    let [b0, b1, v0, v1, o0, o1, o2, o3] = header;
    let order = match [b0, b1] {
        [b'I', b'I'] => ByteOrder::Little,
        [b'M', b'M'] => ByteOrder::Big,
        _ => return Err(ImageError::NotTiff),
    };
    match order.u16([v0, v1]) {
        42 => {}
        43 => return Err(ImageError::Unsupported("BigTIFF files".to_owned())),
        _ => return Err(ImageError::NotTiff),
    }

    let mut source = Source { reader, len, order };
    let mut offset = u64::from(order.u32([o0, o1, o2, o3]));
    let mut seen = Vec::new();
    let mut channels = Vec::new();
    let mut layouts = Vec::new();
    while offset != 0 {
        if seen.contains(&offset) {
            return Err(ImageError::BadFile(
                "the list of pages loops back on itself".to_owned(),
            ));
        }
        if seen.len() >= MAX_CHANNELS {
            return Err(ImageError::LimitExceeded(format!(
                "more than {MAX_CHANNELS} pages"
            )));
        }
        seen.push(offset);
        let (entries, next) = source.read_directory(offset)?;
        let (channel, layout) = source.page(&entries)?;
        channels.push(channel);
        layouts.push(layout);
        offset = next;
    }
    if channels.is_empty() {
        return Err(ImageError::BadFile("the file holds no pages".to_owned()));
    }
    Ok(Parsed {
        order,
        channels,
        layouts,
    })
}
