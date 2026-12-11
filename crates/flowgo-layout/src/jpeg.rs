//! JPEG export: a baseline JPEG encoder that takes the page a strip of
//! eight rows at a time, so a large page never sits in memory whole.
//!
//! The file is baseline sequential JPEG (JFIF) with full-resolution colour
//! (no chroma subsampling, so thin coloured lines keep their colour), the
//! example quantisation tables of ITU T.81 Annex K scaled by a quality
//! from 1 to 100 as libjpeg scales them, and the standard Huffman tables.

use std::io::Write;

use crate::render::{Options, RenderError, Rendered, draw_rgb_bands, pixel_size};
use crate::scene::Scene;

/// The quality used when none is given: small files with no visible
/// blocks around text and lines.
pub const DEFAULT_QUALITY: u8 = 92;

/// Draws `scene` to `out` as a JPEG of `quality` (1 to 100; higher is
/// larger and closer to the drawing).
///
/// Memory use is one band of the drawing (as for [`crate::render_png`])
/// plus eight rows of the image.
pub fn render_jpeg<W: Write>(
    scene: &Scene,
    options: Options,
    quality: u8,
    out: W,
) -> Result<Rendered, RenderError> {
    let (width, height) = pixel_size(scene, options.dpi)?;
    let mut encoder = JpegEncoder::new(out, width, height, options.dpi, quality)?;
    let rendered = draw_rgb_bands(scene, options, width, height, |rows| encoder.write_rows(rows))?;
    encoder.finish()?;
    Ok(rendered)
}

/// The order of the 64 coefficients of a block in the file.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7,
    14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39,
    46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Annex K.1, luminance, in natural (row) order.
const LUMA_QUANT: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17,
    22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78,
    87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/// Annex K.2, chrominance, in natural (row) order.
const CHROMA_QUANT: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

const DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

const AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const AC_LUMA_VALUES: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22,
    0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33,
    0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34,
    0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55,
    0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76,
    0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96,
    0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5,
    0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4,
    0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1,
    0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
];

const AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_CHROMA_VALUES: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13,
    0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62,
    0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29,
    0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54,
    0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75,
    0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94,
    0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3,
    0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2,
    0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea,
    0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
];

/// A Huffman table as codes and lengths, indexed by symbol.
struct Codes {
    code: [u16; 256],
    length: [u8; 256],
}

impl Codes {
    /// Builds the codes of a table given as counts per length and symbols
    /// (ITU T.81 Annex C).
    fn new(bits: &[u8; 16], values: &[u8]) -> Codes {
        let mut codes = Codes {
            code: [0; 256],
            length: [0; 256],
        };
        let mut code = 0u16;
        let mut next = 0usize;
        for (index, &count) in bits.iter().enumerate() {
            for _ in 0..count {
                let symbol = usize::from(values[next]);
                codes.code[symbol] = code;
                codes.length[symbol] = index as u8 + 1;
                code += 1;
                next += 1;
            }
            code <<= 1;
        }
        codes
    }
}

/// Writes the entropy-coded bits, stuffing a zero after each 0xFF byte.
struct Bits<W: Write> {
    out: W,
    buffer: u32,
    count: u32,
    bytes: Vec<u8>,
}

impl<W: Write> Bits<W> {
    fn put(&mut self, value: u16, length: u8) {
        if length == 0 {
            return;
        }
        let length = u32::from(length);
        self.buffer = (self.buffer << length) | (u32::from(value) & ((1 << length) - 1));
        self.count += length;
        while self.count >= 8 {
            let byte = (self.buffer >> (self.count - 8)) as u8;
            self.bytes.push(byte);
            if byte == 0xff {
                self.bytes.push(0);
            }
            self.count -= 8;
        }
        self.buffer &= (1 << self.count) - 1;
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.write_all(&self.bytes)?;
        self.bytes.clear();
        Ok(())
    }

    /// Pads the last byte with one bits, as the standard asks.
    fn finish(&mut self) -> std::io::Result<()> {
        if self.count > 0 {
            let pad = 8 - self.count as u8;
            self.put((1 << pad) - 1, pad);
        }
        self.flush()
    }
}

/// One colour component: its quantisation (divisors in natural order,
/// already including the DCT's scale) and Huffman codes.
struct Component {
    divisors: [f32; 64],
    dc: Codes,
    ac: Codes,
    previous_dc: i32,
}

/// A streaming baseline JPEG encoder for RGB rows.
struct JpegEncoder<W: Write> {
    bits: Bits<W>,
    width: u32,
    height: u32,
    rows_written: u32,
    /// Eight rows of RGB; the strip that is being filled.
    strip: Vec<u8>,
    strip_rows: u32,
    components: [Component; 3],
    cosines: [[f32; 8]; 8],
}

/// The quantisation table of `base` at `quality`, as libjpeg scales it.
fn scaled(base: &[u16; 64], quality: u8) -> [u8; 64] {
    let quality = u32::from(quality.clamp(1, 100));
    let scale = if quality < 50 {
        5000 / quality
    } else {
        200 - 2 * quality
    };
    let mut table = [0u8; 64];
    for (out, &value) in table.iter_mut().zip(base) {
        *out = ((u32::from(value) * scale + 50) / 100).clamp(1, 255) as u8;
    }
    table
}

impl<W: Write> JpegEncoder<W> {
    fn new(mut out: W, width: u32, height: u32, dpi: f64, quality: u8) -> Result<Self, RenderError> {
        if width == 0 || height == 0 || width > 65_535 || height > 65_535 {
            return Err(RenderError::Size(format!(
                "A JPEG is 1 to 65535 pixels on a side, not {width} by {height}."
            )));
        }
        let luma = scaled(&LUMA_QUANT, quality);
        let chroma = scaled(&CHROMA_QUANT, quality);

        let mut head = Vec::with_capacity(700);
        head.extend_from_slice(&[0xff, 0xd8]);
        // JFIF, with the resolution in dots per inch.
        let density = dpi.round().clamp(1.0, 65_535.0) as u16;
        head.extend_from_slice(&[0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, 1]);
        head.extend_from_slice(&density.to_be_bytes());
        head.extend_from_slice(&density.to_be_bytes());
        head.extend_from_slice(&[0, 0]);
        // Quantisation tables, in zigzag order.
        head.extend_from_slice(&[0xff, 0xdb, 0, 132]);
        for (id, table) in [(0u8, &luma), (1, &chroma)] {
            head.push(id);
            head.extend(ZIGZAG.iter().map(|&at| table[at]));
        }
        // Frame: 8 bits, height, width, three components at full resolution.
        head.extend_from_slice(&[0xff, 0xc0, 0, 17, 8]);
        head.extend_from_slice(&(height as u16).to_be_bytes());
        head.extend_from_slice(&(width as u16).to_be_bytes());
        head.extend_from_slice(&[3, 1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]);
        // Huffman tables.
        let tables: [(u8, &[u8; 16], &[u8]); 4] = [
            (0x00, &DC_LUMA_BITS, &DC_VALUES),
            (0x10, &AC_LUMA_BITS, &AC_LUMA_VALUES),
            (0x01, &DC_CHROMA_BITS, &DC_VALUES),
            (0x11, &AC_CHROMA_BITS, &AC_CHROMA_VALUES),
        ];
        for (class, bits, values) in tables {
            let length = 2 + 1 + 16 + values.len();
            head.extend_from_slice(&[0xff, 0xc4]);
            head.extend_from_slice(&(length as u16).to_be_bytes());
            head.push(class);
            head.extend_from_slice(bits);
            head.extend_from_slice(values);
        }
        // Scan of all three components.
        head.extend_from_slice(&[0xff, 0xda, 0, 12, 3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);
        out.write_all(&head)?;

        let mut cosines = [[0f32; 8]; 8];
        for (u, row) in cosines.iter_mut().enumerate() {
            let c = if u == 0 {
                std::f64::consts::FRAC_1_SQRT_2
            } else {
                1.0
            };
            for (x, value) in row.iter_mut().enumerate() {
                let angle = ((2 * x + 1) * u) as f64 * std::f64::consts::PI / 16.0;
                *value = (0.5 * c * angle.cos()) as f32;
            }
        }
        let divisors = |table: &[u8; 64]| {
            let mut divisors = [0f32; 64];
            for (out, &value) in divisors.iter_mut().zip(table) {
                *out = f32::from(value);
            }
            divisors
        };
        let component = |table: &[u8; 64], dc: (&[u8; 16], &[u8]), ac: (&[u8; 16], &[u8])| Component {
            divisors: divisors(table),
            dc: Codes::new(dc.0, dc.1),
            ac: Codes::new(ac.0, ac.1),
            previous_dc: 0,
        };
        Ok(JpegEncoder {
            bits: Bits {
                out,
                buffer: 0,
                count: 0,
                bytes: Vec::with_capacity(64 << 10),
            },
            width,
            height,
            rows_written: 0,
            strip: vec![0; width as usize * 3 * 8],
            strip_rows: 0,
            components: [
                component(
                    &luma,
                    (&DC_LUMA_BITS, &DC_VALUES),
                    (&AC_LUMA_BITS, &AC_LUMA_VALUES),
                ),
                component(
                    &chroma,
                    (&DC_CHROMA_BITS, &DC_VALUES),
                    (&AC_CHROMA_BITS, &AC_CHROMA_VALUES),
                ),
                component(
                    &chroma,
                    (&DC_CHROMA_BITS, &DC_VALUES),
                    (&AC_CHROMA_BITS, &AC_CHROMA_VALUES),
                ),
            ],
            cosines,
        })
    }

    /// Takes whole rows of packed RGB, top to bottom.
    fn write_rows(&mut self, rows: &[u8]) -> Result<(), RenderError> {
        let row_bytes = self.width as usize * 3;
        for row in rows.chunks_exact(row_bytes) {
            if self.rows_written + self.strip_rows >= self.height {
                return Err(RenderError::Encode(
                    "The image has more rows than its height.".to_owned(),
                ));
            }
            let at = self.strip_rows as usize * row_bytes;
            self.strip[at..at + row_bytes].copy_from_slice(row);
            self.strip_rows += 1;
            if self.strip_rows == 8 {
                self.encode_strip()?;
            }
        }
        Ok(())
    }

    /// Ends the image; a last strip of fewer than eight rows repeats its
    /// last row.
    fn finish(mut self) -> Result<(), RenderError> {
        if self.strip_rows > 0 {
            self.encode_strip()?;
        }
        if self.rows_written != self.height {
            return Err(RenderError::Encode(
                "The image has fewer rows than its height.".to_owned(),
            ));
        }
        self.bits.finish()?;
        self.bits.out.write_all(&[0xff, 0xd9])?;
        self.bits.out.flush()?;
        Ok(())
    }

    fn encode_strip(&mut self) -> Result<(), RenderError> {
        let width = self.width as usize;
        let row_bytes = width * 3;
        let filled = self.strip_rows as usize;
        let mut planes = [[0f32; 64]; 3];
        for block_x in 0..width.div_ceil(8) {
            for y in 0..8 {
                let row = &self.strip[y.min(filled - 1) * row_bytes..][..row_bytes];
                for x in 0..8 {
                    let at = (block_x * 8 + x).min(width - 1) * 3;
                    let (r, g, b) = (f32::from(row[at]), f32::from(row[at + 1]), f32::from(row[at + 2]));
                    let i = y * 8 + x;
                    planes[0][i] = 0.299 * r + 0.587 * g + 0.114 * b - 128.0;
                    planes[1][i] = -0.168_736 * r - 0.331_264 * g + 0.5 * b;
                    planes[2][i] = 0.5 * r - 0.418_688 * g - 0.081_312 * b;
                }
            }
            for (index, plane) in planes.iter().enumerate() {
                self.encode_block(index, plane);
            }
        }
        self.bits.flush()?;
        self.rows_written += self.strip_rows;
        self.strip_rows = 0;
        Ok(())
    }

    fn encode_block(&mut self, index: usize, samples: &[f32; 64]) {
        // Two passes of the 8-point DCT: rows, then columns.
        let c = &self.cosines;
        let mut rows = [0f32; 64];
        for (row, line) in rows.chunks_exact_mut(8).zip(samples.chunks_exact(8)) {
            for (out, basis) in row.iter_mut().zip(c) {
                *out = basis.iter().zip(line).map(|(a, b)| a * b).sum();
            }
        }
        let component = &mut self.components[index];
        let mut quantised = [0i32; 64];
        for (v, basis) in c.iter().enumerate() {
            for u in 0..8 {
                let value: f32 = basis.iter().enumerate().map(|(y, a)| a * rows[y * 8 + u]).sum();
                let at = v * 8 + u;
                // Baseline JPEG codes at most 10 bits of magnitude for an AC
                // coefficient (11 for DC), which quality 100 can exceed.
                quantised[at] = ((value / component.divisors[at]).round() as i32).clamp(-1023, 1023);
            }
        }

        let dc = quantised[0];
        let difference = dc - component.previous_dc;
        component.previous_dc = dc;
        let (size, bits) = magnitude(difference);
        self.bits.put(
            component.dc.code[size as usize],
            component.dc.length[size as usize],
        );
        self.bits.put(bits, size);

        let mut run = 0u8;
        for &at in &ZIGZAG[1..] {
            let value = quantised[at];
            if value == 0 {
                run += 1;
                continue;
            }
            while run >= 16 {
                self.bits.put(component.ac.code[0xf0], component.ac.length[0xf0]);
                run -= 16;
            }
            let (size, bits) = magnitude(value);
            let symbol = usize::from((run << 4) | size);
            self.bits
                .put(component.ac.code[symbol], component.ac.length[symbol]);
            self.bits.put(bits, size);
            run = 0;
        }
        if run > 0 {
            self.bits.put(component.ac.code[0], component.ac.length[0]);
        }
    }
}

/// The size category of a coefficient and its extra bits (T.81 F.1.2.1).
fn magnitude(value: i32) -> (u8, u16) {
    let size = (32 - value.unsigned_abs().leading_zeros()) as u8;
    let bits = if value < 0 { value - 1 } else { value };
    (size, (bits as u32 & ((1u32 << size) - 1)) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huffman_tables_are_complete() {
        assert_eq!(AC_LUMA_BITS.iter().map(|&b| usize::from(b)).sum::<usize>(), 162);
        assert_eq!(AC_CHROMA_BITS.iter().map(|&b| usize::from(b)).sum::<usize>(), 162);
        assert_eq!(DC_LUMA_BITS.iter().map(|&b| usize::from(b)).sum::<usize>(), 12);
        assert_eq!(DC_CHROMA_BITS.iter().map(|&b| usize::from(b)).sum::<usize>(), 12);
    }

    #[test]
    fn magnitudes_follow_the_standard() {
        assert_eq!(magnitude(0), (0, 0));
        assert_eq!(magnitude(1), (1, 1));
        assert_eq!(magnitude(-1), (1, 0));
        assert_eq!(magnitude(-3), (2, 0));
        assert_eq!(magnitude(5), (3, 5));
        assert_eq!(magnitude(-5), (3, 2));
    }

    #[test]
    fn quality_scales_like_libjpeg() {
        assert_eq!(scaled(&LUMA_QUANT, 50)[0], 16);
        assert_eq!(scaled(&LUMA_QUANT, 100)[0], 1);
        assert_eq!(scaled(&LUMA_QUANT, 1)[63], 255);
    }

    #[test]
    fn a_flat_grey_image_ends_cleanly() {
        let mut out = Vec::new();
        let mut encoder = JpegEncoder::new(&mut out, 13, 11, 300.0, 90).unwrap();
        encoder.write_rows(&vec![128u8; 13 * 3 * 11]).unwrap();
        encoder.finish().unwrap();
        assert_eq!(&out[..2], &[0xff, 0xd8]);
        assert_eq!(&out[out.len() - 2..], &[0xff, 0xd9]);
    }
}
