//! Finds and opens cell images, in a folder or in a zip archive.
//!
//! * **Folder.** The images in it, and those in its subfolders named by a
//!   number: BD CellView Image Extractor puts every 10,000 events in a
//!   folder of their own, `00000000`, `00010000` and so on (A8 user's
//!   guide, p350). Other subfolders are not looked into.
//! * **Zip.** Every image in the archive, at any depth. The archive is not
//!   unpacked: its directory is read once, and an image when it is opened.
//!   Images of one sample name in two places of the archive (two plates that
//!   both hold a `Sample_001`) are kept apart, and refused when asked for,
//!   because nothing tells which recording is meant.
//! * **Memory.** Event numbers, and 24 bytes per image for a zip or 4 for a
//!   folder, for the last folder or zip read. Read again when it changes.

use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use flowgo_image::zip::{self, MAX_FILE_BYTES, ZipEntry};
use flowgo_image::{EventImage, EventImageName, ImageError};

use crate::error::AppError;

/// The images of one sample.
#[derive(Debug)]
pub(crate) struct SampleImages {
    /// The sample part of the images' names.
    pub sample: String,
    /// The image numbers, ascending.
    pub events: Vec<u64>,
    /// The folder of the archive they are in, without the numbered ones.
    place: String,
    at: At,
}

/// Where each image of a sample is, in the order of `events`.
#[derive(Debug)]
enum At {
    /// Which of the folders holds it.
    Folder(Vec<u32>),
    Zip(Vec<ZipEntry>),
}

impl SampleImages {
    /// The file name of the image at `position` in `events`.
    pub fn file_name(&self, position: usize) -> Option<String> {
        self.events.get(position).map(|&event| {
            EventImageName {
                sample: self.sample.clone(),
                event,
            }
            .file_name()
        })
    }
}

/// When a folder or a file was changed last, and its length.
type Stamp = (Option<SystemTime>, u64);

/// The cell images of a folder or a zip archive, by sample.
#[derive(Debug)]
pub(crate) struct ImageFiles {
    /// The folder and its numbered subfolders, or the archive alone.
    paths: Vec<(PathBuf, Stamp)>,
    is_zip: bool,
    samples: Vec<SampleImages>,
}

/// What was read last.
static LAST: Mutex<Option<Arc<ImageFiles>>> = Mutex::new(None);

fn io_error(path: &Path, error: &std::io::Error) -> AppError {
    AppError::new("io", format!("{} could not be read: {error}", path.display()))
}

fn image_error(path: &Path, error: &ImageError) -> AppError {
    AppError::new("image", format!("{} could not be read: {error}", path.display()))
}

fn stamp(path: &Path) -> std::io::Result<Stamp> {
    let metadata = fs::metadata(path)?;
    Ok((metadata.modified().ok(), metadata.len()))
}

/// Whether a folder is one of the extractor's folders of 10,000 events.
fn is_numbered(name: &str) -> bool {
    name.len() >= 8 && name.bytes().all(|b| b.is_ascii_digit())
}

/// The images of a folder or a zip archive, from those kept when it has not
/// changed.
pub(crate) fn find(source: &Path) -> Result<Arc<ImageFiles>, AppError> {
    let metadata = fs::metadata(source).map_err(|e| io_error(source, &e))?;
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = last.as_ref()
        && kept.path() == source
        && kept.is_unchanged()
    {
        return Ok(Arc::clone(kept));
    }
    // Lets go of the old one first, so that two are never held at once.
    *last = None;
    let built = Arc::new(if metadata.is_dir() {
        ImageFiles::of_folder(source)?
    } else {
        ImageFiles::of_zip(source)?
    });
    *last = Some(Arc::clone(&built));
    Ok(built)
}

/// The place, the sample part and the images found of one sample.
type FoundSample<T> = (String, String, Vec<(u64, T)>);

/// Images as they are found, by sample and place.
struct Found<T> {
    samples: Vec<FoundSample<T>>,
    /// The one added to last: images of a sample come in a row.
    last: usize,
}

impl<T> Found<T> {
    fn new() -> Self {
        Self {
            samples: Vec::new(),
            last: 0,
        }
    }

    fn add(&mut self, place: &str, name: EventImageName, at: T) {
        let same = |(p, s, _): &FoundSample<T>| p == place && *s == name.sample;
        if !self.samples.get(self.last).is_some_and(same) {
            self.last = self.samples.iter().position(same).unwrap_or(self.samples.len());
        }
        match self.samples.get_mut(self.last) {
            Some((_, _, images)) => images.push((name.event, at)),
            None => self
                .samples
                .push((place.to_owned(), name.sample, vec![(name.event, at)])),
        }
    }

    fn sorted(self, wrap: impl Fn(Vec<T>) -> At) -> Vec<SampleImages> {
        let mut samples: Vec<SampleImages> = self
            .samples
            .into_iter()
            .map(|(place, sample, mut images)| {
                images.sort_by_key(|(event, _)| *event);
                images.dedup_by_key(|(event, _)| *event);
                let (events, at) = images.into_iter().unzip();
                SampleImages {
                    sample,
                    events,
                    place,
                    at: wrap(at),
                }
            })
            .collect();
        samples.sort_by(|a, b| (&a.sample, &a.place).cmp(&(&b.sample, &b.place)));
        samples
    }
}

impl ImageFiles {
    fn of_folder(folder: &Path) -> Result<Self, AppError> {
        let mut found = Found::new();
        let mut paths = vec![(
            folder.to_path_buf(),
            stamp(folder).map_err(|e| io_error(folder, &e))?,
        )];
        let mut at = 0;
        while let Some((path, _)) = paths.get(at).cloned() {
            for entry in fs::read_dir(&path).map_err(|e| io_error(&path, &e))? {
                let entry = entry.map_err(|e| io_error(&path, &e))?;
                let name = entry.file_name();
                if let Some(image) = EventImageName::parse(&name) {
                    found.add("", image, at as u32);
                } else if at == 0 && name.to_str().is_some_and(is_numbered) && entry.path().is_dir() {
                    let subfolder = entry.path();
                    let changed = stamp(&subfolder).map_err(|e| io_error(&subfolder, &e))?;
                    paths.push((subfolder, changed));
                }
            }
            at += 1;
        }
        Ok(Self {
            paths,
            is_zip: false,
            samples: found.sorted(At::Folder),
        })
    }

    fn of_zip(path: &Path) -> Result<Self, AppError> {
        let changed = stamp(path).map_err(|e| io_error(path, &e))?;
        let mut file = File::open(path).map_err(|e| io_error(path, &e))?;
        let mut found = Found::new();
        zip::list(&mut file, |name, entry| {
            let (folder, file_name) = name.rsplit_once(['/', '\\']).unwrap_or(("", name));
            // What macOS adds beside each file, under the file's own name.
            if file_name.starts_with("._") {
                return;
            }
            if let Some(image) = EventImageName::parse(file_name) {
                let place = match folder.rsplit_once(['/', '\\']) {
                    Some((above, last)) if is_numbered(last) => above,
                    None if is_numbered(folder) => "",
                    _ => folder,
                };
                found.add(place, image, entry);
            }
        })
        .map_err(|e| image_error(path, &e))?;
        Ok(Self {
            paths: vec![(path.to_path_buf(), changed)],
            is_zip: true,
            samples: found.sorted(At::Zip),
        })
    }

    /// The folder or the archive.
    fn path(&self) -> &Path {
        self.paths.first().map_or(Path::new(""), |(path, _)| path)
    }

    fn is_unchanged(&self) -> bool {
        self.paths
            .iter()
            .all(|(path, then)| then.0.is_some() && stamp(path).is_ok_and(|now| now == *then))
    }

    /// The images that belong to the FCS file `file_name`.
    pub fn of_sample(&self, file_name: &str) -> Result<&SampleImages, AppError> {
        let stem = file_name
            .strip_suffix(".fcs")
            .or_else(|| file_name.strip_suffix(".FCS"))
            .unwrap_or(file_name);
        if self.samples.iter().any(|images| images.sample == stem) {
            return self.named(stem);
        }
        // The longest sample part that ends the name, after a separator.
        let ending = self
            .samples
            .iter()
            .map(|images| images.sample.as_str())
            .filter(|sample| {
                stem.strip_suffix(sample)
                    .is_some_and(|before| before.ends_with(['-', '_', ' ', '.']))
            })
            .max_by_key(|sample| sample.len());
        if let Some(sample) = ending {
            return self.named(sample);
        }
        match self.samples.as_slice() {
            [only] => Ok(only),
            [] => Err(AppError::not_found(format!(
                "{} holds no cell images (files named like Sample_00000001.tiff).",
                self.path().display()
            ))),
            several => Err(AppError::not_found(format!(
                "{} holds images of {} samples ({}), and none is named like {file_name}.",
                self.path().display(),
                several.len(),
                first_few(several.iter().map(|images| images.sample.as_str()))
            ))),
        }
    }

    /// The images with exactly this sample part.
    pub fn named(&self, sample: &str) -> Result<&SampleImages, AppError> {
        let named: Vec<&SampleImages> = self
            .samples
            .iter()
            .filter(|images| images.sample == sample)
            .collect();
        match named.as_slice() {
            [only] => Ok(only),
            [] => Err(AppError::new(
                "image",
                format!("{} holds no images of {sample}.", self.path().display()),
            )),
            several => Err(AppError::invalid(format!(
                "{} holds images of {sample} in {} folders ({}). Choose a zip file or a folder with only one of them.",
                self.path().display(),
                several.len(),
                first_few(several.iter().map(|images| match images.place.as_str() {
                    "" => "the top one",
                    place => place,
                }))
            ))),
        }
    }

    /// Something to open the images with. It keeps an archive's file open,
    /// so opening a sample's images in order goes through the archive once.
    /// Workers that read side by side each need their own.
    pub fn reader(self: &Arc<Self>) -> Result<ImageReader, AppError> {
        let archive = if self.is_zip {
            Some(File::open(self.path()).map_err(|e| io_error(self.path(), &e))?)
        } else {
            None
        };
        Ok(ImageReader {
            files: Arc::clone(self),
            archive,
        })
    }
}

fn first_few<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names.take(5).collect::<Vec<_>>().join(", ")
}

/// Opens the images of an [`ImageFiles`], one at a time.
#[derive(Debug)]
pub(crate) struct ImageReader {
    files: Arc<ImageFiles>,
    archive: Option<File>,
}

impl ImageReader {
    /// Opens the image at `position` in the events of `images`, which are
    /// from the same [`ImageFiles`]. The whole file is read, 0.2 MB for an
    /// A8 image.
    pub fn open(
        &mut self,
        images: &SampleImages,
        position: usize,
    ) -> Result<EventImage<Cursor<Vec<u8>>>, AppError> {
        let gone = || AppError::new("image", format!("{} has no image {position}.", images.sample));
        let name = images.file_name(position).ok_or_else(gone)?;
        let (path, bytes) = match (&images.at, &mut self.archive) {
            (At::Folder(folders), None) => {
                let folder = folders
                    .get(position)
                    .and_then(|&at| self.files.paths.get(at as usize))
                    .ok_or_else(gone)?;
                let path = folder.0.join(name);
                let bytes = read_file(&path);
                (path, bytes)
            }
            (At::Zip(entries), Some(archive)) => {
                let entry = entries.get(position).ok_or_else(gone)?;
                (self.files.path().join(name), zip::read(archive, entry))
            }
            _ => return Err(gone()),
        };
        bytes
            .and_then(|bytes| EventImage::from_reader(Cursor::new(bytes)))
            .map_err(|e| image_error(&path, &e))
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, ImageError> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(u64::from(MAX_FILE_BYTES) + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > u64::from(MAX_FILE_BYTES) {
        return Err(ImageError::LimitExceeded(format!(
            "a file of more than {MAX_FILE_BYTES} bytes"
        )));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(samples: &[(&str, &str)]) -> ImageFiles {
        ImageFiles {
            paths: vec![(PathBuf::from("images"), (None, 0))],
            is_zip: false,
            samples: samples
                .iter()
                .map(|(place, sample)| SampleImages {
                    sample: (*sample).to_owned(),
                    events: vec![1],
                    place: (*place).to_owned(),
                    at: At::Folder(vec![0]),
                })
                .collect(),
        }
    }

    #[test]
    fn matches_the_sample_by_name() {
        let found = files(&[("", "Sample_001"), ("", "Sample_002")]);
        assert_eq!(
            found.of_sample("A01-Sample_001.fcs").unwrap().sample,
            "Sample_001"
        );
        assert_eq!(found.of_sample("Sample_002.fcs").unwrap().sample, "Sample_002");
        assert!(found.of_sample("A03-Sample_003.fcs").is_err());
        // Not a whole part of the name.
        assert!(found.of_sample("XSample_001.fcs").is_err());
        let one = files(&[("", "Anything")]);
        assert_eq!(one.of_sample("A01-Sample_001.fcs").unwrap().sample, "Anything");
        assert!(files(&[]).of_sample("A01.fcs").is_err());
    }

    #[test]
    fn refuses_a_sample_that_is_in_two_places() {
        let found = files(&[
            ("Plate 1", "Sample_001"),
            ("Plate 2", "Sample_001"),
            ("Plate 2", "Sample_002"),
        ]);
        let refused = found.of_sample("A01-Sample_001.fcs").unwrap_err();
        assert!(
            refused.message.contains("Plate 1, Plate 2"),
            "{}",
            refused.message
        );
        assert_eq!(found.of_sample("A02-Sample_002.fcs").unwrap().place, "Plate 2");
    }
}
