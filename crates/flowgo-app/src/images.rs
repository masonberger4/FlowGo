//! Cell images: the per-event TIFFs a BD FACSDiscover A8 writes, shown for
//! the events of a population.
//!
//! * **Finding a sample's images.** The images of a recording sit in a
//!   folder or a zip archive (`image_files.rs`), one TIFF per event, named
//!   `<sample>_<8-digit number>.tiff` (crate `flowgo-image`). It may hold
//!   several samples' images; the ones used are those whose sample part is
//!   the FCS file's name without `.fcs`, or ends it (`Sample_001` for
//!   `A01-Sample_001.fcs`), or, when it holds one sample only, that one.
//! * **Event numbers.** Row `r` of the FCS file (counted from 0) is the
//!   image numbered `r + first`. Whether the A8 counts from 0 or 1 has not
//!   been checked against a recording, so `first` is read from the folder
//!   when it can be: an image numbered 0 means 0, an image numbered with
//!   the sample's event count means 1. Otherwise it is taken as 1 and the
//!   reply says it was assumed. The caller can set it.
//! * **Memory.** An image is read when it is shown and not kept.

use std::path::{Path, PathBuf};

use flowgo_gate::EventMask;
use flowgo_image::EventImageName;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::image_files;
use crate::plot::Frame;
use crate::session::Session;

/// The most events one `images.list` returns.
const MAX_LIMIT: usize = 500;

/// What `images.list` is asked.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageListArgs {
    /// The sample.
    pub sample: u64,
    /// The population, or none for every event.
    #[serde(default)]
    pub population: Option<u64>,
    /// The folder or the zip archive of the sample's images.
    pub folder: PathBuf,
    /// The image number of the file's first event, 0 or 1. Without it, it
    /// is read from the folder where it can be.
    #[serde(default)]
    pub first: Option<u64>,
    /// Events of the population with images to skip.
    #[serde(default)]
    pub offset: usize,
    /// The most events to return, at most 500. Without it, 48.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// One event that has an image.
#[derive(Debug, Clone, Serialize)]
pub struct ImageEvent {
    /// The event's row in the FCS file, counted from 0.
    pub row: u64,
    /// The image's file name in the folder.
    pub file: String,
}

/// What `images.list` found.
#[derive(Debug, Clone, Serialize)]
pub struct ImageList {
    /// The sample part of the image names used.
    pub image_sample: String,
    /// Images of that sample in the folder.
    pub images: u64,
    /// The image number of the file's first event.
    pub first: u64,
    /// How `first` was settled: `asked`, `found` (from the folder) or
    /// `assumed`.
    pub numbering: &'static str,
    /// Events in the population.
    pub population_events: u64,
    /// Events in the population that have an image.
    pub with_images: u64,
    /// Images numbered past the sample's last event: a sign of the wrong
    /// folder or numbering.
    pub past_end: u64,
    /// The events asked for, in file order.
    pub events: Vec<ImageEvent>,
    /// The channels of the first image, by name, in page order.
    pub channels: Vec<String>,
}

/// What `images.read` is asked.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageReadArgs {
    /// The folder or the zip archive of the images.
    pub folder: PathBuf,
    /// The image's file name, as `images.list` gave it.
    pub file: String,
}

/// The image number of the first event, and how it was settled.
pub(crate) fn numbering(
    asked: Option<u64>,
    events: &[u64],
    event_count: u64,
) -> Result<(u64, &'static str), AppError> {
    match asked {
        Some(first @ (0 | 1)) => Ok((first, "asked")),
        Some(_) => Err(AppError::invalid("Image numbers start at 0 or 1.")),
        None if events.first() == Some(&0) => Ok((0, "found")),
        None if events.binary_search(&event_count).is_ok() => Ok((1, "found")),
        None => Ok((1, "assumed")),
    }
}

impl Session {
    /// The events of a population that have cell images in a folder.
    pub fn image_list(&self, arguments: &ImageListArgs) -> Result<ImageList, AppError> {
        let limit = arguments.limit.unwrap_or(48);
        if limit == 0 || limit > MAX_LIMIT {
            return Err(AppError::invalid(format!(
                "A page of cell images holds 1 to {MAX_LIMIT} events."
            )));
        }
        let sample = self.sampled(arguments.sample)?;
        let files = image_files::find(&arguments.folder)?;
        let images = files.of_sample(&sample.record.name)?;
        let numbers = &images.events;
        let (mask, event_count) = self.population_mask(&sample, arguments.population, &[])?;
        let (first, how) = numbering(arguments.first, numbers, event_count)?;

        let has = |row: u64| numbers.binary_search(&(row + first)).is_ok();
        let past_end = numbers
            .iter()
            .filter(|&&n| n < first || n - first >= event_count)
            .count() as u64;
        let mut with_images = 0_u64;
        let mut events = Vec::new();
        let mut take = |row: u64| {
            if has(row) {
                if (with_images as usize) >= arguments.offset && events.len() < limit {
                    events.push(ImageEvent {
                        row,
                        file: EventImageName {
                            sample: images.sample.clone(),
                            event: row + first,
                        }
                        .file_name(),
                    });
                }
                with_images += 1;
            }
        };
        let population_events = match &mask {
            Some(mask) => {
                mask.iter().for_each(|row| take(row as u64));
                EventMask::count(mask)
            }
            None => {
                // Every event: only the numbers in the folder can match.
                for &n in numbers {
                    if n >= first && n - first < event_count {
                        take(n - first);
                    }
                }
                event_count
            }
        };
        let shown = events
            .first()
            .and_then(|event| numbers.binary_search(&(event.row + first)).ok());
        let channels = match shown {
            Some(position) => {
                let image = files.reader()?.open(images, position)?;
                image
                    .channels()
                    .iter()
                    .enumerate()
                    .map(|(at, channel)| {
                        channel
                            .name
                            .clone()
                            .unwrap_or_else(|| format!("Channel {}", at + 1))
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        Ok(ImageList {
            image_sample: images.sample.clone(),
            images: numbers.len() as u64,
            first,
            numbering: how,
            population_events,
            with_images,
            past_end,
            events,
            channels,
        })
    }

    /// Every channel of one cell image, as 32-bit floats.
    ///
    /// The frame's header holds `kind` (`cell`), `width`, `height` and
    /// `channels`, each with its `name` and its finite `min` and `max`
    /// (null when none is finite). The data is each channel's pixels in
    /// turn, top row first, as little-endian 32-bit floats.
    pub fn image_read(&self, arguments: &ImageReadArgs) -> Result<Frame, AppError> {
        let file = Path::new(&arguments.file);
        let name = EventImageName::parse(file)
            .filter(|_| file.components().count() == 1)
            .ok_or_else(|| {
                AppError::invalid(format!("{} is not the name of a cell image.", arguments.file))
            })?;
        let path = arguments.folder.join(file);
        let files = image_files::find(&arguments.folder)?;
        let images = files.named(&name.sample)?;
        let position = images.events.binary_search(&name.event).map_err(|_| {
            AppError::new(
                "image",
                format!("{} holds no {}.", arguments.folder.display(), arguments.file),
            )
        })?;
        let mut image = files.reader()?.open(images, position)?;
        let count = image.channels().len();
        let mut data = Vec::new();
        let mut channels = Vec::with_capacity(count);
        let (mut width, mut height) = (0, 0);
        for at in 0..count {
            let pixels = image.read_channel(at).map_err(|e| image_error(&path, &e))?;
            if at == 0 {
                (width, height) = (pixels.width, pixels.height);
            } else if (pixels.width, pixels.height) != (width, height) {
                return Err(AppError::new(
                    "image",
                    format!("{}: its channels differ in size.", path.display()),
                ));
            }
            let range = pixels.min_max();
            channels.push(serde_json::json!({
                "name": image.channels()[at]
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("Channel {}", at + 1)),
                "min": range.map(|r| r.0),
                "max": range.map(|r| r.1),
            }));
            data.reserve(pixels.data.len() * 4);
            for value in &pixels.data {
                data.extend_from_slice(&value.to_le_bytes());
            }
        }
        Ok(Frame {
            header: serde_json::json!({
                "kind": "cell",
                "width": width,
                "height": height,
                "channels": channels,
            }),
            data,
        })
    }
}

fn image_error(path: &Path, error: &flowgo_image::ImageError) -> AppError {
    AppError::new("image", format!("{} could not be read: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_numbering_from_the_folder() {
        assert_eq!(numbering(None, &[0, 5], 10).unwrap(), (0, "found"));
        assert_eq!(numbering(None, &[3, 10], 10).unwrap(), (1, "found"));
        assert_eq!(numbering(None, &[3, 9], 10).unwrap(), (1, "assumed"));
        assert_eq!(numbering(Some(0), &[3, 10], 10).unwrap(), (0, "asked"));
        assert!(numbering(Some(2), &[], 10).is_err());
    }
}
