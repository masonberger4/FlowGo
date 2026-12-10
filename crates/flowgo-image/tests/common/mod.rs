//! Builds TIFF files in memory, laid out the way the A8's extractor lays
//! them out: each page's strips, then its directory on an even offset, then
//! the values that do not fit in the directory.

#![allow(
    dead_code,
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

/// The pixels of one synthetic page.
#[derive(Clone)]
pub enum Data {
    F32(Vec<f32>),
    U8(Vec<u8>),
    U16(Vec<u16>),
}

/// A tag value.
#[derive(Clone)]
pub enum Value {
    Short(u16),
    Shorts(Vec<u16>),
    Long(u32),
    Longs(Vec<u32>),
    Ascii(String),
    Rational(u32, u32),
    /// A value of any field type, written as given.
    Raw {
        kind: u16,
        count: u32,
        bytes: Vec<u8>,
    },
}

/// One synthetic page.
#[derive(Clone)]
pub struct Page {
    pub name: Option<String>,
    pub width: u32,
    pub height: u32,
    pub data: Data,
    /// Rows per strip; `None` stores the page as one strip.
    pub rows_per_strip: Option<u32>,
    /// Tags added to the page, replacing the builder's own tag of the same
    /// number.
    pub extra: Vec<(u16, Value)>,
    /// Tags left out of the page.
    pub without: Vec<u16>,
}

impl Page {
    pub fn new(name: &str, width: u32, height: u32, data: Data) -> Self {
        Self {
            name: Some(name.to_owned()),
            width,
            height,
            data,
            rows_per_strip: None,
            extra: Vec::new(),
            without: Vec::new(),
        }
    }

    pub fn with(mut self, tag: u16, value: Value) -> Self {
        self.extra.push((tag, value));
        self
    }

    pub fn without(mut self, tag: u16) -> Self {
        self.without.push(tag);
        self
    }

    pub fn strips_of(mut self, rows: u32) -> Self {
        self.rows_per_strip = Some(rows);
        self
    }
}

struct Writer {
    big: bool,
    out: Vec<u8>,
}

impl Writer {
    fn u16(&self, v: u16) -> [u8; 2] {
        if self.big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    }

    fn u32(&self, v: u32) -> [u8; 4] {
        if self.big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    }

    fn encode(&self, value: &Value) -> (u16, u32, Vec<u8>) {
        match value {
            Value::Short(v) => (3, 1, self.u16(*v).to_vec()),
            Value::Shorts(vs) => (3, vs.len() as u32, vs.iter().flat_map(|v| self.u16(*v)).collect()),
            Value::Long(v) => (4, 1, self.u32(*v).to_vec()),
            Value::Longs(vs) => (4, vs.len() as u32, vs.iter().flat_map(|v| self.u32(*v)).collect()),
            Value::Ascii(s) => {
                let mut bytes = s.as_bytes().to_vec();
                bytes.push(0);
                (2, bytes.len() as u32, bytes)
            }
            Value::Rational(n, d) => (5, 1, [self.u32(*n), self.u32(*d)].concat()),
            Value::Raw { kind, count, bytes } => (*kind, *count, bytes.clone()),
        }
    }
}

/// The pixel bytes of a page in the file's byte order.
fn pixel_bytes(data: &Data, big: bool) -> (Vec<u8>, u16, u16, usize) {
    match data {
        Data::F32(v) => (
            v.iter()
                .flat_map(|x| if big { x.to_be_bytes() } else { x.to_le_bytes() })
                .collect(),
            32,
            3,
            4,
        ),
        Data::U8(v) => (v.clone(), 8, 1, 1),
        Data::U16(v) => (
            v.iter()
                .flat_map(|x| if big { x.to_be_bytes() } else { x.to_le_bytes() })
                .collect(),
            16,
            1,
            2,
        ),
    }
}

/// Builds a TIFF holding `pages`, big-endian when `big` is set.
pub fn build(pages: &[Page], big: bool) -> Vec<u8> {
    let mut w = Writer { big, out: Vec::new() };
    w.out.extend_from_slice(if big { b"MM" } else { b"II" });
    w.out.extend_from_slice(&w.u16(42));
    w.out.extend_from_slice(&[0; 12]);
    // Where the offset of the next page directory has to be written.
    let mut link = 4;

    for page in pages {
        let (bytes, bits, format, sample_size) = pixel_bytes(&page.data, big);
        let rows_per_strip = page.rows_per_strip.unwrap_or(page.height).max(1);
        let strip_bytes = rows_per_strip as usize * page.width as usize * sample_size;
        let mut offsets = Vec::new();
        let mut counts = Vec::new();
        for strip in bytes.chunks(strip_bytes.max(1)) {
            offsets.push(w.out.len() as u32);
            counts.push(strip.len() as u32);
            w.out.extend_from_slice(strip);
        }

        let mut tags: Vec<(u16, Value)> = vec![
            (256, Value::Short(page.width as u16)),
            (257, Value::Short(page.height as u16)),
            (258, Value::Short(bits)),
            (259, Value::Short(1)),
            (262, Value::Short(1)),
            (266, Value::Short(1)),
            (273, Value::Longs(offsets)),
            (274, Value::Short(1)),
            (277, Value::Short(1)),
            (278, Value::Short(rows_per_strip as u16)),
            (279, Value::Longs(counts)),
            (282, Value::Rational(1_230_329_216, 16_777_216)),
            (283, Value::Rational(1_476_395_008, 16_777_216)),
            (284, Value::Short(1)),
            (296, Value::Short(3)),
            (339, Value::Short(format)),
        ];
        if let Some(name) = &page.name {
            tags.push((285, Value::Ascii(name.clone())));
        }
        for (tag, value) in &page.extra {
            tags.retain(|(t, _)| t != tag);
            tags.push((*tag, value.clone()));
        }
        tags.retain(|(t, _)| !page.without.contains(t));
        tags.sort_by_key(|(t, _)| *t);

        // A directory starts on an even offset, as in the real files.
        if w.out.len() % 2 == 1 {
            w.out.push(0);
        }
        let directory = w.out.len();
        let link_bytes = w.u32(directory as u32);
        w.out[link..link + 4].copy_from_slice(&link_bytes);
        let mut after = directory + 2 + tags.len() * 12 + 4;
        let mut entries = Vec::new();
        let mut outside = Vec::new();
        for (tag, value) in &tags {
            let (kind, count, mut bytes) = w.encode(value);
            entries.extend_from_slice(&w.u16(*tag));
            entries.extend_from_slice(&w.u16(kind));
            entries.extend_from_slice(&w.u32(count));
            if bytes.len() <= 4 {
                bytes.resize(4, 0);
                entries.extend_from_slice(&bytes);
            } else {
                entries.extend_from_slice(&w.u32(after as u32));
                after += bytes.len();
                outside.extend_from_slice(&bytes);
            }
        }
        let count = w.u16(tags.len() as u16);
        w.out.extend_from_slice(&count);
        w.out.extend_from_slice(&entries);
        link = w.out.len();
        w.out.extend_from_slice(&[0; 4]);
        w.out.extend_from_slice(&outside);
    }
    w.out
}

/// The six channel names of an A8 cell image, in file order.
pub const A8_CHANNELS: [&str; 6] = [
    "LightLoss (Imaging)",
    "FSC",
    "SSC (Imaging)",
    "Imaging_BP/534/46/LP/505",
    "Imaging_BP/598/60/LP/570",
    "Imaging_BP/788/225/LP/675",
];

/// The value the synthetic A8 file holds at one pixel. Some are negative,
/// as in a real file.
pub fn a8_value(channel: usize, x: u32, y: u32) -> f32 {
    channel as f32 * 0.25 + x as f32 * 0.001 - y as f32 * 0.002
}

/// A file with the shape of a real A8 cell image: six pages of 104 by 77
/// 32-bit floats, little-endian, one strip each.
pub fn a8_like() -> Vec<u8> {
    let pages: Vec<Page> = A8_CHANNELS
        .iter()
        .enumerate()
        .map(|(c, name)| {
            let data = (0..77)
                .flat_map(|y| (0..104).map(move |x| a8_value(c, x, y)))
                .collect();
            Page::new(name, 104, 77, Data::F32(data))
        })
        .collect();
    build(&pages, false)
}

/// The offset just past the last page directory of a file made by [`build`].
/// What follows it is only the last page's name and resolution.
pub fn last_directory_end(bytes: &[u8], big: bool) -> usize {
    let u16_at = |at: usize| {
        let pair = [bytes[at], bytes[at + 1]];
        usize::from(if big {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        })
    };
    let u32_at = |at: usize| {
        let four = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        (if big {
            u32::from_be_bytes(four)
        } else {
            u32::from_le_bytes(four)
        }) as usize
    };
    let mut directory = u32_at(4);
    loop {
        let link = directory + 2 + u16_at(directory) * 12;
        match u32_at(link) {
            0 => return link + 4,
            next => directory = next,
        }
    }
}
