//! Reader for the cell images of a BD FACSDiscover A8.
//!
//! The A8 can record an image of every event in six imaging channels. BD
//! FACSChorus keeps them in a CellView file (`.cvw`), whose format is not
//! published, and BD CellView Image Extractor turns that file into one TIFF
//! per event. This crate reads those TIFFs.
//!
//! # What an event's TIFF holds
//!
//! Measured on one file from Mase's A8 on 2026-12-10:
//!
//! * A classic little-endian TIFF with one page per imaging channel, six in
//!   all. The page's name (the `PageName` tag) is the channel's name:
//!   `LightLoss (Imaging)`, `FSC`, `SSC (Imaging)` and one per fluorescence
//!   imaging detector, named by its filters, such as
//!   `Imaging_BP/534/46/LP/505`.
//! * Every page is 104 pixels wide and 77 high, one uncompressed 32-bit float
//!   per pixel in a single strip. Values are small and can be negative; they
//!   are not counts.
//! * Nothing in the file says which event it is. That is in the file's name
//!   alone, `Sample_001_00002934.tiff`, which [`EventImageName`] reads.
//!   The extractor puts the files in folders of 10,000 events, the first
//!   named `00000000` (A8 user's guide, p346 to 350).
//! * A whole sample is large: one event is about 194 KB, so 100,000 events
//!   are about 19 GB of TIFFs.
//!
//! Not yet checked, because it needs an FCS file from the same recording:
//! whether event numbers start at 0 or 1, and which FCS image parameters go
//! with which page.
//!
//! # How the reader behaves
//!
//! * **It reads nothing until asked.** Opening a file reads its header and
//!   its page directories, about 1.5 KB of a 194 KB file. A channel's pixels
//!   are read when [`EventImage::read_channel`] asks for that channel.
//! * **It never crashes on bad input.** Every problem is an [`ImageError`].
//!   Every offset and size in the file is checked against the file's length
//!   before use, so a damaged file cannot ask for more memory than its own
//!   size. There is no `unsafe` code.
//! * **It returns what the file says.** Pixels come back as the stored
//!   values, as `f32`. Scaling them for display is a separate step,
//!   [`Pixels::to_gray8`].
//!
//! TIFFs of other shapes are read when they are simple enough: either byte
//! order, 8-bit or 16-bit whole numbers or 32-bit floats, one sample per
//! pixel, uncompressed strips. Compression, tiles, color pages and BigTIFF
//! are reported as [`ImageError::Unsupported`].
//!
//! Images that are still in a zip archive are read from it one at a time,
//! without unpacking the archive: see [`zip`].
//!
//! # Measurements
//!
//! [`Region`] outlines the cell in one channel's image, and
//! [`Region::measure`] gives its size, shape, brightness and position in any
//! channel, by the definitions of the A8 user's guide.
//!
//! # Example
//!
//! ```no_run
//! use flowgo_image::{EventImage, EventImageName};
//!
//! # fn main() -> Result<(), flowgo_image::ImageError> {
//! let path = "00000000/Sample_001_00002934.tiff";
//! if let Some(name) = EventImageName::parse(path) {
//!     println!("event {} of {}", name.event, name.sample);
//! }
//!
//! let mut image = EventImage::open(path)?;
//! for channel in image.channels() {
//!     println!("{:?}: {} by {}", channel.name, channel.width, channel.height);
//! }
//!
//! // Only now are pixels read, and only this channel's.
//! if let Some(index) = image.channel_index("SSC (Imaging)") {
//!     let pixels = image.read_channel(index)?;
//!     if let Some((low, high)) = pixels.min_max() {
//!         let gray: Vec<u8> = pixels.to_gray8(low, high);
//!         assert_eq!(gray.len(), pixels.data.len());
//!     }
//! }
//! # Ok(())
//! # }
//! ```

mod error;
mod measure;
mod name;
mod tiff;
pub mod zip;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub use error::ImageError;
pub use measure::{Background, ChannelMeasures, Region, automatic_threshold, background, pearson};
pub use name::EventImageName;

use tiff::{ByteOrder, Layout};

/// The most pages (channels) one file may hold.
pub const MAX_CHANNELS: usize = 1024;

/// The most pixels one page may hold: 4096 by 4096.
pub const MAX_PIXELS: u64 = 4096 * 4096;

/// Pixels are read from the file in steps of this many bytes.
const READ_STEP: usize = 64 * 1024;

/// How a page stores each pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PixelType {
    /// Unsigned 8-bit whole numbers.
    U8,
    /// Unsigned 16-bit whole numbers.
    U16,
    /// 32-bit floats, which is what the A8's extractor writes.
    F32,
}

impl PixelType {
    /// The size of one stored pixel in bytes.
    pub fn bytes(self) -> u64 {
        match self {
            PixelType::U8 => 1,
            PixelType::U16 => 2,
            PixelType::F32 => 4,
        }
    }
}

/// The unit of a page's [`Resolution`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResolutionUnit {
    /// No absolute unit; the numbers give only the pixel's shape.
    None,
    /// Pixels per inch.
    Inch,
    /// Pixels per centimeter.
    Centimeter,
}

/// The resolution a page declares, as the file states it.
///
/// The A8 file measured declares 73.33 across and 88 down, per centimeter.
/// That cannot be the size of a cell's pixel, so treat it as the pixel's
/// shape (wider than tall by 88 to 73.33) and not as a physical scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolution {
    /// Pixels per unit across.
    pub x: f64,
    /// Pixels per unit down.
    pub y: f64,
    /// The unit.
    pub unit: ResolutionUnit,
}

/// One imaging channel of an event: one page of the TIFF.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Channel {
    /// The channel's name, from the page's `PageName` tag, such as
    /// `SSC (Imaging)`. `None` when the page has no readable name.
    pub name: Option<String>,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// How the file stores each pixel.
    pub pixel_type: PixelType,
    /// The resolution the page declares, if any.
    pub resolution: Option<Resolution>,
}

/// The pixels of one channel, top row first, left to right in each row.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height` values, as stored in the file.
    pub data: Vec<f32>,
}

impl Pixels {
    /// The value at column `x` of row `y`, counted from the top left.
    pub fn get(&self, x: u32, y: u32) -> Option<f32> {
        (x < self.width).then_some(())?;
        self.row(y)?.get(usize::try_from(x).ok()?).copied()
    }

    /// One row of the image, counted from the top.
    pub fn row(&self, y: u32) -> Option<&[f32]> {
        let width = usize::try_from(self.width).ok()?;
        let start = usize::try_from(y).ok()?.checked_mul(width)?;
        self.data.get(start..start.checked_add(width)?)
    }

    /// The smallest and largest value, leaving out NaN and infinities.
    /// `None` when no value is finite.
    pub fn min_max(&self) -> Option<(f32, f32)> {
        self.data
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .fold(None, |range, v| match range {
                None => Some((v, v)),
                Some((low, high)) => Some((low.min(v), high.max(v))),
            })
    }

    /// The image as 8-bit gray for display: `low` and everything under it is
    /// 0, `high` and everything over it is 255, and values between are spread
    /// evenly. NaN is 0. When `high` is not above `low`, every pixel is 0.
    pub fn to_gray8(&self, low: f32, high: f32) -> Vec<u8> {
        let span = high - low;
        self.data
            .iter()
            .map(|&v| {
                if span > 0.0 && span.is_finite() {
                    // A float to integer cast saturates and sends NaN to 0.
                    (((v - low) / span).clamp(0.0, 1.0) * 255.0).round() as u8
                } else {
                    0
                }
            })
            .collect()
    }
}

/// The images of one event: a TIFF with one page per imaging channel.
///
/// Opening reads the page directories only. Pixels are read from the file
/// each time a channel is asked for, and nothing is kept between calls.
#[derive(Debug)]
pub struct EventImage<R> {
    reader: R,
    order: ByteOrder,
    channels: Vec<Channel>,
    layouts: Vec<Layout>,
}

impl EventImage<File> {
    /// Opens a cell image file.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ImageError> {
        Self::from_reader(File::open(path)?)
    }
}

impl<R: Read + Seek> EventImage<R> {
    /// Reads the header and the page directories from `reader`.
    pub fn from_reader(mut reader: R) -> Result<Self, ImageError> {
        let parsed = tiff::parse(&mut reader)?;
        Ok(Self {
            reader,
            order: parsed.order,
            channels: parsed.channels,
            layouts: parsed.layouts,
        })
    }

    /// The channels, in the order the file stores them.
    pub fn channels(&self) -> &[Channel] {
        &self.channels
    }

    /// The index of the channel with exactly this name.
    pub fn channel_index(&self, name: &str) -> Option<usize> {
        self.channels.iter().position(|c| c.name.as_deref() == Some(name))
    }

    /// Reads one channel's pixels from the file.
    pub fn read_channel(&mut self, index: usize) -> Result<Pixels, ImageError> {
        let mut data = Vec::new();
        let (width, height) = self.read_channel_into(index, &mut data)?;
        Ok(Pixels { width, height, data })
    }

    /// Reads one channel's pixels into `out`, replacing what it held, and
    /// returns the channel's width and height. Reusing one buffer saves an
    /// allocation per image when many events are shown.
    pub fn read_channel_into(&mut self, index: usize, out: &mut Vec<f32>) -> Result<(u32, u32), ImageError> {
        let Self {
            reader,
            order,
            channels,
            layouts,
        } = self;
        let (Some(channel), Some(layout)) = (channels.get(index), layouts.get(index)) else {
            return Err(ImageError::OutOfRange(format!(
                "channel {index} of a file with {} channels",
                channels.len()
            )));
        };
        out.clear();
        let pixels = u64::from(channel.width) * u64::from(channel.height);
        let reserved = usize::try_from(pixels)
            .ok()
            .and_then(|n| out.try_reserve_exact(n).ok());
        if reserved.is_none() {
            return Err(ImageError::LimitExceeded(format!(
                "no memory for {pixels} pixels"
            )));
        }

        let mut buffer = vec![0u8; READ_STEP];
        for &(offset, len) in &layout.strips {
            reader.seek(SeekFrom::Start(offset))?;
            let mut left = len;
            while left > 0 {
                let step = usize::try_from(left).map_or(READ_STEP, |left| left.min(READ_STEP));
                let Some(bytes) = buffer.get_mut(..step) else {
                    break;
                };
                reader.read_exact(bytes)?;
                match channel.pixel_type {
                    PixelType::U8 => out.extend(bytes.iter().map(|&b| f32::from(b))),
                    PixelType::U16 => {
                        out.extend(bytes.chunks_exact(2).map(|c| f32::from(order.u16([c[0], c[1]]))));
                    }
                    PixelType::F32 => out.extend(
                        bytes
                            .chunks_exact(4)
                            .map(|c| f32::from_bits(order.u32([c[0], c[1], c[2], c[3]]))),
                    ),
                }
                left -= step as u64;
            }
        }
        Ok((channel.width, channel.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(width: u32, height: u32, data: &[f32]) -> Pixels {
        Pixels {
            width,
            height,
            data: data.to_vec(),
        }
    }

    #[test]
    fn rows_and_single_values_are_addressed_from_the_top_left() {
        let p = pixels(3, 2, &[0.0, 1.0, 2.0, 10.0, 11.0, 12.0]);
        assert_eq!(p.row(1), Some(&[10.0, 11.0, 12.0][..]));
        assert_eq!(p.row(2), None);
        assert_eq!(p.get(2, 0), Some(2.0));
        assert_eq!(p.get(0, 1), Some(10.0));
        assert_eq!(p.get(3, 0), None);
        assert_eq!(p.get(0, 2), None);
    }

    #[test]
    fn min_max_leaves_out_values_that_are_not_finite() {
        let p = pixels(5, 1, &[f32::NAN, -0.25, f32::INFINITY, 0.5, f32::NEG_INFINITY]);
        assert_eq!(p.min_max(), Some((-0.25, 0.5)));
        assert_eq!(pixels(1, 1, &[f32::NAN]).min_max(), None);
        assert_eq!(pixels(0, 0, &[]).min_max(), None);
    }

    #[test]
    fn gray_spreads_the_range_and_clamps_outside_it() {
        let p = pixels(6, 1, &[-1.0, 0.0, 0.5, 1.0, 2.0, f32::NAN]);
        assert_eq!(p.to_gray8(0.0, 1.0), vec![0, 0, 128, 255, 255, 0]);
        assert_eq!(p.to_gray8(1.0, 1.0), vec![0; 6]);
        assert_eq!(p.to_gray8(1.0, 0.0), vec![0; 6]);
        assert_eq!(p.to_gray8(f32::NEG_INFINITY, f32::INFINITY), vec![0; 6]);
    }
}
