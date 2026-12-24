//! Measurements of cells from their images, as parameters of the sample.
//!
//! `images.measure` outlines the cell in every image of a sample, or of a
//! population, and measures its size, shape, brightness and position in the
//! channels asked for (`flowgo_image`, module `measure`, has the
//! definitions). The results are parameters like any other, such as
//! `Image Eccentricity (SSC)`: they can be plotted, gated and used in
//! statistics. Their names start with "Image" so that they are never taken
//! for the A8's own image measurements in the FCS file. An event without an
//! image, or outside the population, has no value.
//!
//! The run is filed as the t-SNE runs are (module `embed`): one step of
//! undo, `embed.list` lists it, `embed.remove` removes it, `embed.status`
//! says how far it is and `embed.cancel` stops it.
//!
//! **Whether an image belongs to its event.** An image carries a number
//! only, and whether the A8 counts from 0 or 1 is not known, so a wrong
//! guess would give every cell its neighbor's measurements without a sign
//! of it. Before measuring, the brightness of a few hundred images is
//! compared with what the FCS file has for the same channel (its `-A`
//! parameter) under both ways of counting. Neighbors in a file are
//! different cells, so only the right way agrees. When neither the images
//! at hand nor this comparison settles it, the run is refused until the
//! caller says which.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use flowgo_gate::{CHUNK_EVENTS, EventSource};
use flowgo_image::{ChannelMeasures, EventImage, EventImageName, Pixels, Region};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::embed::{Axis, EmbedSpec, Jobs, Made, Method, RunReport, cancelled};
use crate::error::AppError;
use crate::image_files::{self, ImageFiles, SampleImages};
use crate::images::numbering;
use crate::plot::{Frame, read_error};
use crate::session::Session;

/// Images looked at to choose the threshold and check the numbering.
const LOOK: usize = 400;
/// Images a worker takes at a time.
const BLOCK: usize = 32;
/// The most workers.
const WORKERS: usize = 8;
/// The fewest images that can settle the numbering.
const MIN_COMPARED: usize = 30;
/// The agreement (Spearman's correlation) the right numbering must reach.
const AGREES: f64 = 0.5;
/// How far it must be ahead of the other one.
const AHEAD: f64 = 0.3;
/// Below this, the images do not look like this sample's.
const STRANGER: f64 = 0.2;

/// What can be measured, by the names of the A8 user's guide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// The pixels inside the outline: one number per cell.
    Size,
    /// One minus the short over the long axis.
    Eccentricity,
    /// The mean distance of the light from its center.
    RadialMoment,
    /// The spread of the light along its longest axis.
    LongAxis,
    /// The spread of the light along its shortest axis.
    ShortAxis,
    /// The light inside the outline.
    Total,
    /// The brightest pixel.
    Max,
    /// The light inside the outline over the brightest pixel.
    Diffusivity,
    /// The column of the light's center.
    CenterX,
    /// The row of the light's center.
    CenterY,
    /// How far two fluorescence channels rise and fall together.
    Correlation,
    /// The distance between two fluorescence channels' centers.
    CenterDistance,
}

impl Measure {
    /// Every measurement, in the order their parameters are made.
    const ALL: [Measure; 12] = [
        Measure::Size,
        Measure::Eccentricity,
        Measure::RadialMoment,
        Measure::LongAxis,
        Measure::ShortAxis,
        Measure::Total,
        Measure::Max,
        Measure::Diffusivity,
        Measure::CenterX,
        Measure::CenterY,
        Measure::Correlation,
        Measure::CenterDistance,
    ];

    fn title(self) -> &'static str {
        match self {
            Measure::Size => "Size",
            Measure::Eccentricity => "Eccentricity",
            Measure::RadialMoment => "Radial Moment",
            Measure::LongAxis => "Long Axis Moment",
            Measure::ShortAxis => "Short Axis Moment",
            Measure::Total => "Total Intensity",
            Measure::Max => "Max Intensity",
            Measure::Diffusivity => "Diffusivity",
            Measure::CenterX => "Center of Mass X",
            Measure::CenterY => "Center of Mass Y",
            Measure::Correlation => "Correlation",
            Measure::CenterDistance => "Delta Center of Mass",
        }
    }

    /// Whether it compares two channels.
    fn of_pairs(self) -> bool {
        matches!(self, Measure::Correlation | Measure::CenterDistance)
    }

    fn of_channel(self, measures: &ChannelMeasures) -> f64 {
        match self {
            Measure::Eccentricity => measures.eccentricity,
            Measure::RadialMoment => measures.radial_moment,
            Measure::LongAxis => measures.long_axis,
            Measure::ShortAxis => measures.short_axis,
            Measure::Total => measures.total,
            Measure::Max => measures.max,
            Measure::Diffusivity => measures.diffusivity,
            Measure::CenterX => measures.center_x,
            Measure::CenterY => measures.center_y,
            Measure::Size | Measure::Correlation | Measure::CenterDistance => f64::NAN,
        }
    }
}

/// The settings of a run, as the workspace file stores them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageMethod {
    /// The folder or zip of the images.
    pub folder: PathBuf,
    /// The image number of the file's first event, 0 or 1.
    pub first: u64,
    /// The channel the cell's outline is taken from.
    pub outline: String,
    /// How far above the background a pixel of the cell is, in that
    /// channel's units.
    pub threshold: f64,
    /// The channels measured.
    pub channels: Vec<String>,
    /// What is measured.
    pub measures: Vec<Measure>,
    /// When the run was made, in milliseconds since 1970. Part of the key
    /// of its values, so that measuring again after the images changed
    /// never gives back the old ones.
    pub made: u64,
}

/// What `images.check` is asked.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageCheckArgs {
    /// The sample.
    pub sample: u64,
    /// The folder or zip of its images.
    pub folder: PathBuf,
    /// The image number of the file's first event, 0 or 1, when the person
    /// has said so.
    #[serde(default)]
    pub first: Option<u64>,
    /// The channel to outline cells in. Without it, the side scatter image.
    #[serde(default)]
    pub outline: Option<String>,
}

/// What a look at some of a sample's images gives.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImageCheck {
    /// The images' channels, by name, in page order.
    pub channels: Vec<String>,
    /// The channel outlines are taken from.
    pub outline: String,
    /// The automatic threshold, when the images have any noise to go by.
    pub threshold: Option<f64>,
    /// The image number of the file's first event.
    pub first: u64,
    /// How `first` was settled: `asked`, `found` (from the image numbers),
    /// `matched` (from the comparison) or `assumed` (not settled).
    pub numbering: &'static str,
    /// The parameter of the file the images were compared with.
    pub parameter: Option<String>,
    /// Images compared.
    pub compared: u64,
    /// The agreement when numbers start at 0, and at 1: Spearman's
    /// correlation.
    pub agreement: Option<[f64; 2]>,
    /// What speaks against the numbering or the images.
    pub warning: Option<String>,
}

/// What `images.outline` is asked.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageOutlineArgs {
    /// The folder or zip of the images.
    pub folder: PathBuf,
    /// The image's file name, as `images.list` gave it.
    pub file: String,
    /// The channel to outline the cell in.
    pub outline: String,
    /// How far above the background the cell is.
    pub threshold: f64,
}

/// What `images.measure` is asked.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageMeasureArgs {
    /// The sample.
    pub sample: u64,
    /// The population, or none for every event with an image.
    #[serde(default)]
    pub population: Option<u64>,
    /// The folder or zip of the images.
    pub folder: PathBuf,
    /// The image number of the file's first event, 0 or 1. Without it, it
    /// is worked out, and the run is refused when it cannot be.
    #[serde(default)]
    pub first: Option<u64>,
    /// The channel to outline cells in. Without it, the side scatter image.
    #[serde(default)]
    pub outline: Option<String>,
    /// How far above the background the cell is. Without it, the automatic
    /// threshold.
    #[serde(default)]
    pub threshold: Option<f64>,
    /// The channels to measure. Without it, every one.
    #[serde(default)]
    pub channels: Option<Vec<String>>,
    /// What to measure. Without it, everything.
    #[serde(default)]
    pub measures: Option<Vec<Measure>>,
}

/// One parameter a run makes: a measurement of the cell, of the channel at
/// a position of the run's channels, or of two.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Output {
    Cell,
    Channel(Measure, usize),
    Pair(Measure, usize, usize),
}

/// The names of an image's channels, in page order.
fn channel_names<R: std::io::Read + std::io::Seek>(image: &EventImage<R>) -> Vec<String> {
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

/// Whether a channel shows scatter or light loss rather than fluorescence.
fn is_scatter(channel: &str) -> bool {
    ["LightLoss", "FSC", "SSC"]
        .iter()
        .any(|start| channel.starts_with(start))
}

/// A channel's name as parameters show it: `SSC` for `SSC (Imaging)`, and
/// `534/46` for `Imaging_BP/534/46/LP/505`.
fn short(channel: &str) -> &str {
    if let Some(filters) = channel.strip_prefix("Imaging_BP/") {
        let mut slashes = filters.match_indices('/').map(|(at, _)| at);
        return slashes.nth(1).map_or(filters, |end| &filters[..end]);
    }
    channel.strip_suffix(" (Imaging)").unwrap_or(channel)
}

/// The parameters that `measures` of `channels` make, with their names.
fn outputs(channels: &[String], measures: &[Measure]) -> Vec<(Output, String)> {
    let mut labels: Vec<&str> = channels.iter().map(|c| short(c)).collect();
    // Two channels that shorten to the same are told apart in full.
    let clash = |at: usize| {
        labels
            .iter()
            .enumerate()
            .any(|(b, l)| b != at && *l == labels[at])
    };
    let clashes: Vec<bool> = (0..labels.len()).map(clash).collect();
    for (at, clash) in clashes.into_iter().enumerate() {
        if clash {
            labels[at] = &channels[at];
        }
    }
    let glowing: Vec<usize> = (0..channels.len())
        .filter(|at| !is_scatter(&channels[*at]))
        .collect();
    let mut made = Vec::new();
    for measure in Measure::ALL.into_iter().filter(|m| measures.contains(m)) {
        let title = measure.title();
        if measure == Measure::Size {
            made.push((Output::Cell, format!("Image {title}")));
        } else if measure.of_pairs() {
            for (at, &a) in glowing.iter().enumerate() {
                for &b in &glowing[at + 1..] {
                    made.push((
                        Output::Pair(measure, a, b),
                        format!("Image {title} ({} to {})", labels[a], labels[b]),
                    ));
                }
            }
        } else {
            for (at, label) in labels.iter().enumerate() {
                made.push((Output::Channel(measure, at), format!("Image {title} ({label})")));
            }
        }
    }
    made
}

fn image_error(error: &flowgo_image::ImageError) -> AppError {
    AppError::new("image", format!("A cell image could not be read: {error}"))
}

fn read_named<R: std::io::Read + std::io::Seek>(
    image: &mut EventImage<R>,
    channel: &str,
) -> Result<(Pixels, f64), AppError> {
    let at = channel_names(image)
        .iter()
        .position(|name| name == channel)
        .ok_or_else(|| AppError::not_found(format!("The image has no channel {channel}.")))?;
    let shape = image.channels()[at].pixel_shape();
    let pixels = image.read_channel(at).map_err(|e| image_error(&e))?;
    Ok((pixels, shape))
}

/// Measures one cell into `out`, one value per output. Returns whether it
/// has an outline.
fn measure_one<R: std::io::Read + std::io::Seek>(
    image: &mut EventImage<R>,
    method: &ImageMethod,
    outputs: &[(Output, String)],
    out: &mut Vec<f32>,
) -> Result<bool, AppError> {
    let (outline, _) = read_named(image, &method.outline)?;
    let region = Region::find(&outline, method.threshold);
    let mut channels = Vec::with_capacity(method.channels.len());
    for name in &method.channels {
        let (pixels, shape) = if *name == method.outline {
            (outline.clone(), read_shape(image, name))
        } else {
            read_named(image, name)?
        };
        let measures = region.measure(&pixels, shape);
        channels.push((pixels, shape, measures));
    }
    for (output, _) in outputs {
        let value = match *output {
            Output::Cell => region.size() as f64,
            Output::Channel(measure, at) => measure.of_channel(&channels[at].2),
            Output::Pair(Measure::Correlation, a, b) => region.correlation(&channels[a].0, &channels[b].0),
            Output::Pair(_, a, b) => channels[a].2.center_distance(&channels[b].2, channels[a].1),
        };
        out.push(value as f32);
    }
    Ok(region.size() > 0)
}

fn read_shape<R: std::io::Read + std::io::Seek>(image: &EventImage<R>, channel: &str) -> f64 {
    let at = channel_names(image).iter().position(|name| name == channel);
    at.map_or(1.0, |at| image.channels()[at].pixel_shape())
}

/// What the workers have done together.
#[derive(Default)]
struct Tally {
    done: u64,
    outlined: u64,
    unread: u64,
    problem: Option<AppError>,
}

/// Measures the images of `events` (rows of the sample's file).
pub(crate) fn measure(
    method: &ImageMethod,
    file_name: &str,
    events: &[u64],
    jobs: &Jobs,
) -> Result<Made, AppError> {
    let files = image_files::find(&method.folder)?;
    let images = files.of_sample(file_name)?;
    // Positions in the image list, and places in `events`.
    let work: Vec<(usize, usize)> = events
        .iter()
        .enumerate()
        .filter_map(|(at, row)| Some((images.events.binary_search(&(row + method.first)).ok()?, at)))
        .collect();
    if work.is_empty() {
        return Err(AppError::invalid("None of these events has a cell image."));
    }
    let wanted = outputs(&method.channels, &method.measures);
    let total = work.len() as u64;
    jobs.set("Measuring cell images", 0, total);

    let next = AtomicUsize::new(0);
    let tally = Mutex::new(Tally::default());
    let worker = || -> Result<Vec<(usize, Vec<f32>)>, AppError> {
        let mut reader = files.reader()?;
        let mut found = Vec::new();
        loop {
            let start = next.fetch_add(BLOCK, Ordering::Relaxed);
            let Some(block) = work
                .get(start..work.len().min(start + BLOCK))
                .filter(|b| !b.is_empty())
            else {
                return Ok(found);
            };
            let mut part = Tally::default();
            for &(position, at) in block {
                if jobs.cancelled() {
                    return Err(cancelled());
                }
                let mut values = Vec::with_capacity(wanted.len());
                let measured = reader
                    .open(images, position)
                    .and_then(|mut image| measure_one(&mut image, method, &wanted, &mut values));
                part.done += 1;
                match measured {
                    Ok(outlined) => {
                        part.outlined += u64::from(outlined);
                        found.push((at, values));
                    }
                    Err(problem) => {
                        part.unread += 1;
                        part.problem.get_or_insert(problem);
                    }
                }
            }
            let mut tally = tally.lock().unwrap_or_else(PoisonError::into_inner);
            tally.done += part.done;
            tally.outlined += part.outlined;
            tally.unread += part.unread;
            if tally.problem.is_none() {
                tally.problem = part.problem;
            }
            jobs.set("Measuring cell images", tally.done, total);
        }
    };
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(WORKERS)
        .min(work.len().div_ceil(BLOCK));
    let results: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..workers).map(|_| scope.spawn(worker)).collect();
        threads
            .into_iter()
            .map(std::thread::ScopedJoinHandle::join)
            .collect()
    });

    let mut columns = vec![vec![f32::NAN; events.len()]; wanted.len()];
    for result in results {
        let found = result.map_err(|_| AppError::internal("Measuring the cell images failed."))??;
        for (at, values) in found {
            for (column, value) in columns.iter_mut().zip(values) {
                column[at] = value;
            }
        }
    }
    let tally = tally.into_inner().unwrap_or_else(PoisonError::into_inner);
    let measured = total - tally.unread;
    if measured == 0 {
        return Err(tally
            .problem
            .unwrap_or_else(|| AppError::internal("No cell image could be read.")));
    }
    let mut summary = format!("{measured} cells measured");
    if tally.outlined < measured {
        summary.push_str(&format!(", {} without an outline", measured - tally.outlined));
    }
    if tally.unread > 0 {
        summary.push_str(&format!(", {} images could not be read", tally.unread));
    }
    Ok(Made {
        outputs: columns,
        summary,
        used: Some(measured),
    })
}

/// The ranks of values, equal values sharing the middle of theirs.
fn ranks(values: &[f64]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_unstable_by(|a, b| values[*a].total_cmp(&values[*b]));
    let mut ranks = vec![0.0; values.len()];
    let mut start = 0;
    while start < order.len() {
        let same = order[start..]
            .iter()
            .take_while(|at| values[**at] == values[order[start]])
            .count()
            .max(1);
        for at in &order[start..start + same] {
            ranks[*at] = start as f64 + (same - 1) as f64 / 2.0;
        }
        start += same;
    }
    ranks
}

/// Spearman's correlation, 0 when either side is flat.
fn agreement(a: &[f64], b: &[f64]) -> f64 {
    let pairs: Vec<(f64, f64)> = ranks(a).into_iter().zip(ranks(b)).collect();
    let r = flowgo_image::pearson(&pairs);
    if r.is_finite() { r } else { 0.0 }
}

/// The start of numbering the agreements speak for, if either.
fn settled(agreement: [f64; 2], compared: usize) -> Option<u64> {
    let (best, other, first) = if agreement[0] > agreement[1] {
        (agreement[0], agreement[1], 0)
    } else {
        (agreement[1], agreement[0], 1)
    };
    (compared >= MIN_COMPARED && best >= AGREES && best - other >= AHEAD).then_some(first)
}

/// Up to `most` positions spread evenly over `count`.
fn spread(count: usize, most: usize) -> impl Iterator<Item = usize> {
    let taken = count.min(most);
    (0..taken).map(move |at| at * count / taken)
}

impl Session {
    /// Looks at some of a sample's images: their channels, the threshold
    /// that suits them, and which event each belongs to.
    fn look(
        &self,
        sample: &Sampled,
        files: &Arc<ImageFiles>,
        images: &SampleImages,
        asked: Option<u64>,
        outline: Option<&str>,
        threshold: Option<f64>,
    ) -> Result<ImageCheck, AppError> {
        let events = self.source(sample, &[])?.event_count();
        let (mut first, mut how) = numbering(asked, &images.events, events)?;
        let mut reader = files.reader()?;
        let positions: Vec<usize> = spread(images.events.len(), LOOK).collect();
        // The first image that opens tells the channels.
        let mut channels = None;
        let mut problem = None;
        for position in positions.iter().take(20) {
            match reader.open(images, *position) {
                Ok(image) => {
                    channels = Some(channel_names(&image));
                    break;
                }
                Err(error) => problem = Some(error),
            }
        }
        let channels = channels.ok_or_else(|| {
            problem.unwrap_or_else(|| AppError::not_found("The sample has no cell images."))
        })?;
        let outline = match outline {
            Some(name) if channels.iter().any(|c| c == name) => name.to_owned(),
            Some(name) => {
                return Err(AppError::not_found(format!("The images have no channel {name}.")));
            }
            None => channels
                .iter()
                .find(|c| c.starts_with("SSC"))
                .or_else(|| channels.iter().find(|c| c.starts_with("FSC")))
                .or_else(|| channels.first())
                .cloned()
                .ok_or_else(|| AppError::not_found("The images have no channels."))?,
        };
        // The parameter of the file that shows the same light, for the
        // outline's channel or the first that has one.
        let twin = std::iter::once(&outline).chain(&channels).find_map(|channel| {
            sample
                .position(&format!("{channel}-A"))
                .filter(|position| *position < sample.file_parameters())
                .map(|position| (channel.clone(), position))
        });

        let mut kept: Vec<(u64, Pixels, Option<Pixels>)> = Vec::new();
        for position in positions {
            let Ok(mut image) = reader.open(images, position) else {
                continue;
            };
            let Ok((pixels, _)) = read_named(&mut image, &outline) else {
                continue;
            };
            let other = match &twin {
                Some((channel, _)) if *channel != outline => {
                    read_named(&mut image, channel).ok().map(|(pixels, _)| pixels)
                }
                _ => None,
            };
            kept.push((images.events[position], pixels, other));
        }
        let backgrounds: Vec<_> = kept
            .iter()
            .filter_map(|(_, pixels, _)| flowgo_image::background(pixels))
            .collect();
        let automatic = flowgo_image::automatic_threshold(&backgrounds);

        let mut compared = 0;
        let mut agreements = None;
        if let (Some((_, position)), Some(threshold)) = (&twin, threshold.or(automatic)) {
            let mut column = vec![0.0; usize::try_from(events).unwrap_or(0)];
            let mut source = self.source(sample, &[*position])?;
            for (at, block) in column.chunks_mut(CHUNK_EVENTS).enumerate() {
                source
                    .read(*position, (at * CHUNK_EVENTS) as u64, block)
                    .map_err(|e| read_error(&e))?;
            }
            let (mut light, mut zero, mut one) = (Vec::new(), Vec::new(), Vec::new());
            for (number, pixels, other) in &kept {
                // Only events that exist under both ways of counting.
                let at = usize::try_from(*number).unwrap_or(usize::MAX);
                let (Some(before), Some(same)) =
                    (at.checked_sub(1).and_then(|b| column.get(b)), column.get(at))
                else {
                    continue;
                };
                let total = Region::find(pixels, threshold)
                    .measure(other.as_ref().unwrap_or(pixels), 1.0)
                    .total;
                if total.is_finite() && before.is_finite() && same.is_finite() {
                    light.push(total);
                    zero.push(*same);
                    one.push(*before);
                }
            }
            compared = light.len();
            if compared >= MIN_COMPARED {
                agreements = Some([agreement(&light, &zero), agreement(&light, &one)]);
            }
        }

        let parameter = twin.map(|(_, position)| sample.names[position].clone());
        let mut warning = None;
        if let (Some(both), Some(name)) = (agreements, &parameter) {
            match settled(both, compared) {
                Some(right) if how == "assumed" => (first, how) = (right, "matched"),
                Some(right) if right != first => {
                    warning = Some(format!(
                        "The images are as bright as the file's {name} when their numbers start at {right}, not at {first}."
                    ));
                }
                None if both[0].max(both[1]) < STRANGER => {
                    warning = Some(format!(
                        "The brightness of these images does not follow the file's {name}, whether their numbers start at 0 or 1. They may be another sample's."
                    ));
                }
                _ => {}
            }
        }
        Ok(ImageCheck {
            channels,
            outline,
            threshold: automatic,
            first,
            numbering: how,
            parameter,
            compared: compared as u64,
            agreement: agreements,
            warning,
        })
    }

    /// Looks at some of a sample's images before measuring them.
    pub fn image_check(&self, arguments: &ImageCheckArgs) -> Result<ImageCheck, AppError> {
        let sample = self.sampled(arguments.sample)?;
        let files = image_files::find(&arguments.folder)?;
        let images = files.of_sample(&sample.record.name)?;
        self.look(
            &sample,
            &files,
            images,
            arguments.first,
            arguments.outline.as_deref(),
            None,
        )
    }

    /// The outline of one cell, to show over its images.
    ///
    /// The frame's header holds `kind` (`outline`), `width`, `height` and
    /// `size`, the pixels inside. The data is one byte per pixel, top row
    /// first: 1 inside and 0 outside.
    pub fn image_outline(&self, arguments: &ImageOutlineArgs) -> Result<Frame, AppError> {
        let wrong = || AppError::invalid(format!("{} is not the name of a cell image.", arguments.file));
        check_threshold(arguments.threshold)?;
        let name = EventImageName::parse(&arguments.file).ok_or_else(wrong)?;
        let files = image_files::find(&arguments.folder)?;
        let images = files.named(&name.sample)?;
        let position = images
            .events
            .binary_search(&name.event)
            .map_err(|_| AppError::not_found(format!("There is no image {}.", arguments.file)))?;
        let mut image = files.reader()?.open(images, position)?;
        let (pixels, _) = read_named(&mut image, &arguments.outline)?;
        let region = Region::find(&pixels, arguments.threshold);
        Ok(Frame {
            header: serde_json::json!({
                "kind": "outline",
                "width": pixels.width,
                "height": pixels.height,
                "size": region.size(),
            }),
            data: region.inside().iter().map(|inside| u8::from(*inside)).collect(),
        })
    }

    /// Measures the cell images of a sample or a population and adds the
    /// measurements to the sample as parameters, as one step of undo.
    pub fn measure_images(&self, arguments: ImageMeasureArgs) -> Result<RunReport, AppError> {
        if let Some(threshold) = arguments.threshold {
            check_threshold(threshold)?;
        }
        let sample = self.sampled(arguments.sample)?;
        let files = image_files::find(&arguments.folder)?;
        let images = files.of_sample(&sample.record.name)?;
        let look = self.look(
            &sample,
            &files,
            images,
            arguments.first,
            arguments.outline.as_deref(),
            arguments.threshold,
        )?;
        if look.numbering == "assumed" {
            return Err(AppError::new(
                "numbering",
                "FlowGo could not tell which event each image belongs to, because it does not know whether the image numbers start at 0 or 1. Choose one, after checking a few cells against their plot.",
            ));
        }
        let threshold = arguments.threshold.or(look.threshold).ok_or_else(|| {
            AppError::invalid("These images have no background noise to set a threshold by. Type one.")
        })?;
        let channels = match arguments.channels {
            None => look.channels.clone(),
            Some(chosen) => {
                if let Some(missing) = chosen.iter().find(|c| !look.channels.contains(c)) {
                    return Err(AppError::not_found(format!(
                        "The images have no channel {missing}."
                    )));
                }
                // In page order, each once.
                look.channels
                    .iter()
                    .filter(|c| chosen.contains(c))
                    .cloned()
                    .collect()
            }
        };
        let measures = arguments.measures.unwrap_or_else(|| Measure::ALL.to_vec());
        let base: Vec<String> = outputs(&channels, &measures)
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        if base.is_empty() {
            return Err(AppError::invalid(
                "Choose at least one channel and one measurement.",
            ));
        }
        let made = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0));
        let spec = EmbedSpec {
            method: Method::Images(ImageMethod {
                folder: arguments.folder,
                first: look.first,
                outline: look.outline,
                threshold,
                channels,
                measures,
                made,
            }),
            population: arguments.population,
            inputs: Vec::new(),
            events: None,
            seed: 0,
        };
        let axes = vec![Axis::Most; base.len()];
        self.add_run(&sample, spec, Vec::new(), &base, &axes)
    }
}

fn check_threshold(threshold: f64) -> Result<(), AppError> {
    if threshold.is_finite() && threshold > 0.0 {
        Ok(())
    } else {
        Err(AppError::invalid("The threshold must be above 0."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(channels: &[&str], measures: &[Measure]) -> Vec<String> {
        let channels: Vec<String> = channels.iter().map(|c| (*c).to_owned()).collect();
        outputs(&channels, measures)
            .into_iter()
            .map(|(_, name)| name)
            .collect()
    }

    #[test]
    fn parameters_are_named_for_the_measurement_and_the_channel() {
        let channels = [
            "SSC (Imaging)",
            "Imaging_BP/534/46/LP/505",
            "Imaging_BP/598/60/LP/570",
        ];
        assert_eq!(
            names(
                &channels,
                &[Measure::Correlation, Measure::Size, Measure::Eccentricity]
            ),
            [
                "Image Size",
                "Image Eccentricity (SSC)",
                "Image Eccentricity (534/46)",
                "Image Eccentricity (598/60)",
                "Image Correlation (534/46 to 598/60)",
            ]
        );
        // Two filters with the same first part are named in full.
        assert_eq!(
            names(
                &["Imaging_BP/534/46/LP/505", "Imaging_BP/534/46/LP/520"],
                &[Measure::Max]
            ),
            [
                "Image Max Intensity (Imaging_BP/534/46/LP/505)",
                "Image Max Intensity (Imaging_BP/534/46/LP/520)",
            ]
        );
        assert!(names(&channels[..1], &[Measure::Correlation]).is_empty());
        assert_eq!(short("Imaging_BP/534"), "534");
    }

    #[test]
    fn the_numbering_needs_clear_agreement() {
        assert_eq!(settled([0.05, 0.9], 200), Some(1));
        assert_eq!(settled([0.9, 0.05], 200), Some(0));
        assert_eq!(settled([0.9, 0.05], 10), None, "too few images");
        assert_eq!(settled([0.8, 0.7], 200), None, "both agree");
        assert_eq!(settled([0.1, 0.4], 200), None, "neither agrees");
    }

    #[test]
    fn agreement_goes_by_rank_and_shares_ties() {
        assert_eq!(ranks(&[3.0, 1.0, 1.0, 9.0]), [2.0, 0.5, 0.5, 3.0]);
        assert!((agreement(&[1.0, 2.0, 3.0, 4.0], &[1.0, 10.0, 100.0, 1e6]) - 1.0).abs() < 1e-12);
        assert_eq!(agreement(&[1.0, 2.0, 3.0], &[5.0, 5.0, 5.0]), 0.0);
        assert_eq!(spread(3, 400).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(spread(1000, 4).collect::<Vec<_>>(), [0, 250, 500, 750]);
        assert_eq!(spread(0, 4).count(), 0);
    }
}
