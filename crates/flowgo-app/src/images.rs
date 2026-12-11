//! Cell images: the per-event TIFFs a BD FACSDiscover A8 writes, shown for
//! the events of a population.
//!
//! * **Finding a sample's images.** The images of a recording sit in a
//!   folder, one TIFF per event, named `<sample>_<8-digit number>.tiff`
//!   (crate `flowgo-image`). The folder may hold several samples' images;
//!   the ones used are those whose sample part is the FCS file's name
//!   without `.fcs`, or ends it (`Sample_001` for `A01-Sample_001.fcs`), or,
//!   when the folder holds one sample only, that one.
//! * **Event numbers.** Row `r` of the FCS file (counted from 0) is the
//!   image numbered `r + first`. Whether the A8 counts from 0 or 1 has not
//!   been checked against a recording, so `first` is read from the folder
//!   when it can be: an image numbered 0 means 0, an image numbered with
//!   the sample's event count means 1. Otherwise it is taken as 1 and the
//!   reply says it was assumed. The caller can set it.
//! * **Memory.** The folder's index is the sorted event numbers only, kept
//!   for the last folder read and read again when the folder changes. An
//!   image is read when it is shown and not kept.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use flowgo_gate::EventMask;
use flowgo_image::{EventImage, EventImageName};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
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
    /// The folder of the sample's images.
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
    /// The folder of the images.
    pub folder: PathBuf,
    /// The image's file name, as `images.list` gave it.
    pub file: String,
}

/// The event numbers of one sample's images in a folder.
#[derive(Debug)]
struct Index {
    folder: PathBuf,
    modified: Option<SystemTime>,
    /// Sorted event numbers of each sample part found, by sample part.
    samples: Vec<(String, Vec<u64>)>,
}

/// The index of the folder read last.
static LAST: Mutex<Option<Arc<Index>>> = Mutex::new(None);

fn io_error(path: &Path, error: &std::io::Error) -> AppError {
    AppError::new("io", format!("{} could not be read: {error}", path.display()))
}

/// The folder's index, from the one kept when the folder has not changed.
fn index(folder: &Path) -> Result<Arc<Index>, AppError> {
    let modified = fs::metadata(folder)
        .map_err(|e| io_error(folder, &e))?
        .modified()
        .ok();
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = last.as_ref()
        && kept.folder == folder
        && kept.modified.is_some()
        && kept.modified == modified
    {
        return Ok(Arc::clone(kept));
    }
    let mut samples: Vec<(String, Vec<u64>)> = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| io_error(folder, &e))? {
        let entry = entry.map_err(|e| io_error(folder, &e))?;
        let Some(name) = EventImageName::parse(entry.file_name()) else {
            continue;
        };
        match samples.iter_mut().find(|(sample, _)| *sample == name.sample) {
            Some((_, events)) => events.push(name.event),
            None => samples.push((name.sample, vec![name.event])),
        }
    }
    for (_, events) in &mut samples {
        events.sort_unstable();
        events.dedup();
    }
    samples.sort_by(|a, b| a.0.cmp(&b.0));
    let built = Arc::new(Index {
        folder: folder.to_path_buf(),
        modified,
        samples,
    });
    *last = Some(Arc::clone(&built));
    Ok(built)
}

/// The sample part of the images that belong to the FCS file `file_name`.
fn matching<'a>(index: &'a Index, file_name: &str) -> Result<&'a (String, Vec<u64>), AppError> {
    let stem = file_name
        .strip_suffix(".fcs")
        .or_else(|| file_name.strip_suffix(".FCS"))
        .unwrap_or(file_name);
    if let Some(exact) = index.samples.iter().find(|(sample, _)| sample == stem) {
        return Ok(exact);
    }
    // The longest sample part that ends the name, after a separator.
    let ending = index
        .samples
        .iter()
        .filter(|(sample, _)| {
            stem.strip_suffix(sample.as_str())
                .is_some_and(|before| before.ends_with(['-', '_', ' ', '.']))
        })
        .max_by_key(|(sample, _)| sample.len());
    if let Some(found) = ending {
        return Ok(found);
    }
    match index.samples.as_slice() {
        [only] => Ok(only),
        [] => Err(AppError::not_found(format!(
            "{} holds no cell images (files named like Sample_00000001.tiff).",
            index.folder.display()
        ))),
        several => Err(AppError::not_found(format!(
            "{} holds images of {} samples ({}), and none is named like {file_name}.",
            index.folder.display(),
            several.len(),
            several
                .iter()
                .take(5)
                .map(|(sample, _)| sample.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// The image number of the first event, and how it was settled.
fn numbering(asked: Option<u64>, events: &[u64], event_count: u64) -> Result<(u64, &'static str), AppError> {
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
        let index = index(&arguments.folder)?;
        let (image_sample, numbers) = matching(&index, &sample.record.name)?;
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
                            sample: image_sample.clone(),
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
        let channels = match events.first() {
            Some(event) => {
                let path = arguments.folder.join(&event.file);
                let image = EventImage::open(&path).map_err(|e| image_error(&path, &e))?;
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
            image_sample: image_sample.clone(),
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
        let name = Path::new(&arguments.file);
        if name.components().count() != 1 || EventImageName::parse(name).is_none() {
            return Err(AppError::invalid(format!(
                "{} is not the name of a cell image.",
                arguments.file
            )));
        }
        let path = arguments.folder.join(name);
        let mut image = EventImage::open(&path).map_err(|e| image_error(&path, &e))?;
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

    fn index(samples: &[(&str, &[u64])]) -> Index {
        Index {
            folder: PathBuf::from("images"),
            modified: None,
            samples: samples
                .iter()
                .map(|(name, events)| ((*name).to_owned(), events.to_vec()))
                .collect(),
        }
    }

    #[test]
    fn matches_the_sample_by_name() {
        let found = index(&[("Sample_001", &[1]), ("Sample_002", &[1])]);
        assert_eq!(matching(&found, "A01-Sample_001.fcs").unwrap().0, "Sample_001");
        assert_eq!(matching(&found, "Sample_002.fcs").unwrap().0, "Sample_002");
        assert!(matching(&found, "A03-Sample_003.fcs").is_err());
        // Not a whole part of the name.
        assert!(matching(&found, "XSample_001.fcs").is_err());
        let one = index(&[("Anything", &[1])]);
        assert_eq!(matching(&one, "A01-Sample_001.fcs").unwrap().0, "Anything");
        assert!(matching(&index(&[]), "A01.fcs").is_err());
    }

    #[test]
    fn reads_the_numbering_from_the_folder() {
        assert_eq!(numbering(None, &[0, 5], 10).unwrap(), (0, "found"));
        assert_eq!(numbering(None, &[3, 10], 10).unwrap(), (1, "found"));
        assert_eq!(numbering(None, &[3, 9], 10).unwrap(), (1, "assumed"));
        assert_eq!(numbering(Some(0), &[3, 10], 10).unwrap(), (0, "asked"));
        assert!(numbering(Some(2), &[], 10).is_err());
    }
}
