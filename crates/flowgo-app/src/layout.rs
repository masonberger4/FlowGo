//! Layouts: pages of plots and overlays, and their export to PNG, SVG and
//! PDF.
//!
//! A layout is stored in the journal under [`LAYOUT_KIND`] as one small
//! JSON object ([`LayoutRecord`]), so creating, changing and removing one
//! are steps of undo. A plot's layer names a sample and a population; the
//! data is counted when the page is drawn and is never stored.
//!
//! Drawing is done by `flowgo-layout`. This module fills in the data: for
//! each layer it counts the population into bins, on all processors (see
//! `page_data`) and through the event cache, so a page of many overlays holds only the bins
//! of its layers, a few kilobytes each, whatever the size of the samples.
//! The image is written band by band, so its resolution does not change the
//! memory an export takes either. The file's extension picks its format:
//! `.png` or `.jpg`, or `.svg` and `.pdf`, whose lines and text are shapes that stay
//! sharp at any size. A batch to `.pdf` is one file with a page per sample
//! (or per sheet of tiles).
//!
//! A layer whose sample, population or parameter is gone does not stop the
//! page: the rest is drawn and the reply lists what was left out.
//!
//! A batch repeats a layout over the samples of a group, FlowJo's
//! iteration by sample: on each sample's page every layer that is not a
//! control shows that sample, with the population of the same name path.
//! The pages are counted a few at a time (or one sheet of tiles at a time),
//! so a batch over many plates takes the memory of a few.
//!
//! Layouts come in with a FlowJo workspace and go back out with a save
//! for FlowJo: see `flowjo::layouts`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use flowgo_journal::{CommandError, Edit, Effect, Step};
use flowgo_layout::model::parse_color;
use flowgo_layout::pptx::{Deck, PptxError};
use flowgo_layout::render::{MAX_PIXELS, below_box};
use flowgo_layout::vector::MAX_POINTS;
use flowgo_layout::{
    AxisScene, Body, Item, ItemKind, LayerScene, LayoutRecord, Options, Page, PdfWriter, PlotItem, PlotScene,
    RenderError, Scene, SceneItem, TextScene, TickScene, render_jpeg, render_pdf, render_png, render_svg,
    text_box_size,
};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::error::AppError;
use crate::page_data::{PageData, Request, drawn_layers, spread_out};
use crate::page_titles;
use crate::plot::{Axis, Frame};
use crate::sample::SampleRecord;
use crate::session::{Open, SampleRow, Session, WorkspaceState, run};

/// The journal kind of a layout object.
pub const LAYOUT_KIND: &str = "layout";

/// The bins along the axis of a layout's histogram.
const HISTOGRAM_BINS: u32 = 256;
/// The bins along each axis of a layout's density plot.
const DENSITY_BINS: u32 = 128;

/// The bins along each axis of a plot.
pub(crate) fn plot_bins(plot: &PlotItem) -> u32 {
    if plot.y_param.is_some() {
        DENSITY_BINS
    } else {
        HISTOGRAM_BINS
    }
}

/// The dots per inch an export has when none is asked for.
const EXPORT_DPI: f64 = 300.0;
/// The range of dots per inch an export may have.
const DPI_RANGE: std::ops::RangeInclusive<f64> = 36.0..=1200.0;
/// The pixels per point of the editor's picture when none is asked for.
const PREVIEW_SCALE: f64 = 1.5;
/// The memory one band of an image may take while it is drawn.
pub(crate) const BAND_BYTES: usize = 8 << 20;

/// The quality of a JPEG export.
const JPEG_QUALITY: u8 = flowgo_layout::jpeg::DEFAULT_QUALITY;

/// One layout as the interface gets it.
#[derive(Debug, Clone, Serialize)]
pub struct LayoutRow {
    /// The layout's id, which never changes.
    pub id: u64,
    /// The layout.
    #[serde(flatten)]
    pub layout: LayoutRecord,
}

/// What a command that changes layouts reports.
#[derive(Debug, Clone, Serialize)]
pub struct LayoutReport {
    /// False when there was nothing to do.
    pub done: bool,
    /// The step's label, as the Edit menu shows it.
    pub label: Option<String>,
    /// The ids of the layouts the step created.
    pub ids: Vec<u64>,
    /// Every layout after the step.
    pub layouts: Vec<LayoutRow>,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// The arguments of `layouts.create`.
#[derive(Debug, Deserialize)]
pub struct CreateLayout {
    /// The layout's name. Without one it is named "Layout" and a number.
    #[serde(default)]
    pub name: Option<String>,
}

/// The arguments of `layouts.update`.
#[derive(Debug, Deserialize)]
pub struct UpdateLayout {
    /// The layout to change.
    pub id: u64,
    /// The whole layout as it should be.
    pub layout: LayoutRecord,
    /// What the step is called in the Edit menu, such as "Move plot".
    #[serde(default)]
    pub label: Option<String>,
}

/// The arguments of `layouts.remove`.
#[derive(Debug, Deserialize)]
pub struct LayoutArgs {
    /// The layout.
    pub id: u64,
}

/// The arguments of `layouts.render`.
#[derive(Debug, Deserialize)]
pub struct RenderArgs {
    /// The layout.
    pub id: u64,
    /// Pixels per point of the picture, 0.25 to 4. 1.5 when left out.
    #[serde(default)]
    pub scale: Option<f64>,
    /// Draw the page a batch makes for this sample instead of the layout
    /// as stored.
    #[serde(default)]
    pub sample: Option<u64>,
}

/// The arguments of `layouts.export`.
#[derive(Debug, Deserialize)]
pub struct ExportArgs {
    /// The layout.
    pub id: u64,
    /// The file to write: `.png`, `.jpg` (or `.jpeg`), `.svg`, `.pdf` or
    /// `.pptx` (a PowerPoint
    /// deck of one slide). `.png` is added when it has no extension.
    pub path: PathBuf,
    /// Dots per inch of a PNG, 36 to 1200. 300 when left out.
    #[serde(default)]
    pub dpi: Option<f64>,
}

/// The kind of file a layout is exported as, from its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// An image of pixels.
    Png,
    /// An image of pixels, smaller than a PNG but not exact.
    Jpeg,
    /// A vector drawing for the web and drawing programs.
    Svg,
    /// A vector document; a batch puts every page in one file.
    Pdf,
    /// A PowerPoint deck of PNG pictures, a slide per page; a batch puts
    /// every page in one file.
    Pptx,
}

impl ExportFormat {
    /// Whether the file is shapes, sized in points, not pixels.
    fn vector(self) -> bool {
        matches!(self, ExportFormat::Svg | ExportFormat::Pdf)
    }

    /// Whether a batch puts every page in one file.
    fn one_file(self) -> bool {
        matches!(self, ExportFormat::Pdf | ExportFormat::Pptx)
    }
}

/// The reply of `layouts.export`.
#[derive(Debug, Clone, Serialize)]
pub struct ExportReport {
    /// The file written.
    pub path: PathBuf,
    /// The file's format.
    pub format: ExportFormat,
    /// The image's width: pixels for a PNG, points for SVG and PDF.
    pub width: u32,
    /// The image's height, in the same unit as the width.
    pub height: u32,
    /// The file's size in bytes.
    pub bytes: u64,
    /// What was left out of the page and why, one sentence each.
    pub warnings: Vec<String>,
}

/// How a batch puts its samples into images.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrange {
    /// One image of the whole page per sample.
    #[default]
    Pages,
    /// One image of tiles, a tile per sample, each the part of the page
    /// that holds the items. A new image starts when one is full.
    Grid,
}

/// The arguments of `layouts.batch`.
#[derive(Debug, Deserialize)]
pub struct BatchArgs {
    /// The layout.
    pub id: u64,
    /// The group whose samples the layout is repeated over.
    #[serde(default)]
    pub group: Option<u64>,
    /// The samples it is repeated over, in this order. Not with a group.
    #[serde(default)]
    pub samples: Option<Vec<u64>>,
    /// The file to write: `.png`, `.jpg`, `.svg`, `.pdf` or `.pptx`. A PDF holds
    /// every page in this one file, and a PowerPoint deck a slide per page. With more than one PNG or SVG image, each gets
    /// this name with a number (and, for pages, the sample's name) before
    /// the extension.
    pub path: PathBuf,
    /// Dots per inch, 36 to 1200. 300 when left out.
    #[serde(default)]
    pub dpi: Option<f64>,
    /// Pages or a grid of tiles. Pages when left out.
    #[serde(default)]
    pub arrange: Arrange,
    /// The tiles in a row of the grid, 1 to 24. 1 when left out, which
    /// gives a row per sample.
    #[serde(default)]
    pub columns: Option<u32>,
}

/// One image a batch wrote.
#[derive(Debug, Clone, Serialize)]
pub struct BatchFile {
    /// The file.
    pub path: PathBuf,
    /// Its width: pixels for a PNG, points for SVG and PDF (of the first
    /// page).
    pub width: u32,
    /// Its height, in the same unit as the width.
    pub height: u32,
    /// Its pages: 1, or for a PDF the pages it holds.
    pub pages: usize,
    /// Its size in bytes.
    pub bytes: u64,
}

/// The reply of `layouts.batch`.
#[derive(Debug, Clone, Serialize)]
pub struct BatchReport {
    /// The files' format.
    pub format: ExportFormat,
    /// The images written, in the order of the samples.
    pub files: Vec<BatchFile>,
    /// How many samples were drawn.
    pub samples: usize,
    /// What was left out and why, one sentence each.
    pub warnings: Vec<String>,
}

/// The most warnings a batch reports.
const BATCH_WARNINGS: usize = 50;

/// The names from the top of the tree down to a population.
pub(crate) fn name_path(sample: &Sampled, id: u64) -> Option<Vec<String>> {
    let def = sample.def.as_ref()?;
    let mut path = Vec::new();
    let mut at = Some(id);
    while let Some(id) = at {
        let (_, stored) = def.populations().find(|(other, _)| other.0 == id)?;
        path.push(stored.name.clone());
        at = stored.parent.map(|parent| parent.0);
        if path.len() > 1024 {
            return None;
        }
    }
    path.reverse();
    Some(path)
}

/// The population of a sample that has this path of names.
pub(crate) fn at_name_path(sample: &Sampled, path: &[String]) -> Option<u64> {
    let def = sample.def.as_ref()?;
    let mut parent = None;
    for name in path {
        let (id, _) = def
            .populations()
            .find(|(_, stored)| stored.parent.map(|p| p.0) == parent && stored.name == *name)?;
        parent = Some(id.0);
    }
    parent
}

/// A sample's name as part of a file name.
pub(crate) fn file_part(name: &str) -> String {
    let stem = name
        .strip_suffix(".fcs")
        .or_else(|| name.strip_suffix(".FCS"))
        .unwrap_or(name);
    let part: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    part.trim_matches(['_', '.']).to_owned()
}

/// `path` with `-suffix` before its extension.
fn numbered(path: &Path, suffix: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = match path.extension() {
        Some(extension) => format!("{stem}-{suffix}.{}", extension.to_string_lossy()),
        None => format!("{stem}-{suffix}"),
    };
    path.with_file_name(name)
}

/// The file of a batch's page number `at` of `pages`, for the sample `name`.
fn page_path(path: &Path, at: usize, pages: usize, name: &str) -> PathBuf {
    let digits = pages.to_string().len();
    let suffix = format!("{at:0digits$}-{}", file_part(name));
    numbered(path, suffix.trim_end_matches('-'))
}

/// The part of a page its items take, as left, top, right, bottom in
/// points: what a tile of a grid shows.
fn extent(scene: &Scene) -> Option<[f64; 4]> {
    let mut bounds: Option<[f64; 4]> = None;
    for item in &scene.items {
        let [left, top, right, bottom] = match item {
            SceneItem::Plot(plot) => {
                let longest = plot
                    .layers()
                    .iter()
                    .map(|layer| layer.label.chars().count())
                    .max()
                    .unwrap_or(0);
                let legend = if plot.legend {
                    24.0 + 5.5 * longest as f64
                } else {
                    0.0
                };
                [
                    plot.x - 50.0,
                    plot.y - 10.0,
                    plot.x + (plot.width + 14.0).max(legend),
                    plot.y + plot.height + below_box(plot),
                ]
            }
            SceneItem::Text(text) => {
                let [width, height] = text_box_size(&text.text, text.size, text.width, text.height);
                [text.x, text.y, text.x + width, text.y + height]
            }
            SceneItem::Shape(shape) => [shape.x, shape.y, shape.x + shape.width, shape.y + shape.height],
            SceneItem::Label(label) => {
                let left = label.x - label.anchor * label.room;
                [
                    left,
                    label.y - label.size,
                    left + label.room,
                    label.y + label.size * 0.3,
                ]
            }
        };
        bounds = Some(match bounds {
            Some([l, t, r, b]) => [l.min(left), t.min(top), r.max(right), b.max(bottom)],
            None => [left, top, right, bottom],
        });
    }
    let [left, top, right, bottom] = bounds?;
    const PAD: f64 = 6.0;
    let (left, top) = ((left - PAD).max(0.0), (top - PAD).max(0.0));
    let (right, bottom) = ((right + PAD).min(scene.width), (bottom + PAD).min(scene.height));
    (right > left && bottom > top).then_some([left, top, right, bottom])
}

/// A scene's items moved by `dx`, `dy` points.
fn moved(items: Vec<SceneItem>, dx: f64, dy: f64) -> impl Iterator<Item = SceneItem> {
    items.into_iter().map(move |item| match item {
        SceneItem::Plot(mut plot) => {
            plot.x += dx;
            plot.y += dy;
            SceneItem::Plot(plot)
        }
        SceneItem::Text(mut text) => {
            text.x += dx;
            text.y += dy;
            SceneItem::Text(text)
        }
        SceneItem::Shape(mut shape) => {
            shape.x += dx;
            shape.y += dy;
            SceneItem::Shape(shape)
        }
        SceneItem::Label(mut label) => {
            label.x += dx;
            label.y += dy;
            SceneItem::Label(label)
        }
    })
}

pub(crate) fn checked_dpi(dpi: Option<f64>) -> Result<f64, AppError> {
    let dpi = dpi.unwrap_or(EXPORT_DPI);
    if dpi.is_finite() && DPI_RANGE.contains(&dpi) {
        Ok(dpi)
    } else {
        Err(AppError::invalid(format!(
            "An image has {} to {} dots per inch.",
            DPI_RANGE.start(),
            DPI_RANGE.end()
        )))
    }
}

pub(crate) fn checked_path(path: &Path) -> Result<(PathBuf, ExportFormat), AppError> {
    let mut path = path.to_path_buf();
    if path.as_os_str().is_empty() {
        return Err(AppError::invalid("The image needs a file name."));
    }
    if path.extension().is_none() {
        path.set_extension("png");
    }
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let format = match extension.as_str() {
        "png" => ExportFormat::Png,
        "jpg" | "jpeg" => ExportFormat::Jpeg,
        "svg" => ExportFormat::Svg,
        "pdf" => ExportFormat::Pdf,
        "pptx" => ExportFormat::Pptx,
        _ => {
            return Err(AppError::invalid(format!(
                "FlowGo writes pictures as .png, .jpg, .svg, .pdf or .pptx, not .{extension}."
            )));
        }
    };
    Ok((path, format))
}

/// The part file beside `path` that an export writes before it is moved
/// into place.
fn part_of(path: &Path) -> PathBuf {
    let mut part = path.to_path_buf().into_os_string();
    part.push(".part");
    PathBuf::from(part)
}

fn io_error(path: &Path) -> impl Fn(std::io::Error) -> AppError + '_ {
    move |error| AppError::new("io", format!("{} could not be written: {error}.", path.display()))
}

/// Writes a file with `write` beside the target and moves it into place
/// when it is complete, so a failed export never leaves half a file under
/// the name asked for. Gives `write`'s result and the file's size.
fn write_whole<T>(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<T, AppError>,
) -> Result<(T, u64), AppError> {
    let part = part_of(path);
    let io = io_error(path);
    let written = (|| -> Result<T, AppError> {
        let mut out = BufWriter::new(File::create(&part).map_err(&io)?);
        let done = write(&mut out)?;
        out.flush().map_err(&io)?;
        out.get_ref().sync_all().map_err(&io)?;
        Ok(done)
    })();
    let done = match written {
        Ok(done) => done,
        Err(error) => {
            let _ = fs::remove_file(&part);
            return Err(error);
        }
    };
    if let Err(error) = fs::rename(&part, path) {
        let _ = fs::remove_file(&part);
        return Err(io(error));
    }
    Ok((done, fs::metadata(path).map_or(0, |meta| meta.len())))
}

/// A page's size in whole points.
fn points(scene: &Scene) -> (u32, u32) {
    (scene.width.round() as u32, scene.height.round() as u32)
}

/// Writes a scene to a file of `format` and gives its width and height
/// (pixels, or points for a vector file) and the file's size.
pub(crate) fn write_image(
    scene: &Scene,
    dpi: f64,
    format: ExportFormat,
    path: &Path,
    name: &str,
) -> Result<(u32, u32, u64), AppError> {
    let ((width, height), bytes) = write_whole(path, |out| match format {
        ExportFormat::Png => render_png(
            scene,
            Options {
                dpi,
                band_bytes: BAND_BYTES,
            },
            out,
        )
        .map(|done| (done.width, done.height))
        .map_err(render_error),
        ExportFormat::Jpeg => render_jpeg(
            scene,
            Options {
                dpi,
                band_bytes: BAND_BYTES,
            },
            JPEG_QUALITY,
            out,
        )
        .map(|done| (done.width, done.height))
        .map_err(render_error),
        ExportFormat::Svg => render_svg(scene, out)
            .map(|()| points(scene))
            .map_err(render_error),
        ExportFormat::Pdf => render_pdf(scene, out)
            .map(|()| points(scene))
            .map_err(render_error),
        ExportFormat::Pptx => {
            let mut deck = Deck::new(&mut *out, scene.width, scene.height).map_err(deck_error)?;
            let slide = deck
                .add(
                    scene,
                    Options {
                        dpi,
                        band_bytes: BAND_BYTES,
                    },
                    name,
                )
                .map_err(deck_error)?;
            deck.finish().map_err(deck_error)?;
            Ok((slide.rendered.width, slide.rendered.height))
        }
    })?;
    Ok((width, height, bytes))
}

fn deck_error(error: PptxError) -> AppError {
    match error {
        PptxError::Render(error) => render_error(error),
        PptxError::Io(error) => AppError::new("io", format!("The deck could not be written: {error}.")),
        PptxError::TooLarge(why) => AppError::invalid(why),
    }
}

/// Where a batch's pages go: a file each, or the pages of one PDF or
/// PowerPoint deck.
enum BatchOut {
    Files {
        dpi: f64,
        format: ExportFormat,
        files: Vec<BatchFile>,
    },
    Pdf {
        path: PathBuf,
        writer: Option<Box<PdfWriter<BufWriter<File>>>>,
        size: (u32, u32),
    },
    Deck {
        path: PathBuf,
        dpi: f64,
        deck: Option<Box<Deck<BufWriter<File>>>>,
        size: (u32, u32),
    },
}

impl BatchOut {
    fn new(dpi: f64, format: ExportFormat, path: &Path) -> BatchOut {
        match format {
            ExportFormat::Pdf => BatchOut::Pdf {
                path: path.to_path_buf(),
                writer: None,
                size: (0, 0),
            },
            ExportFormat::Pptx => BatchOut::Deck {
                path: path.to_path_buf(),
                dpi,
                deck: None,
                size: (0, 0),
            },
            _ => BatchOut::Files {
                dpi,
                format,
                files: Vec::new(),
            },
        }
    }

    /// Writes one page, to `path` when each page is its own file. `name`
    /// is a slide's alternative text.
    fn page(&mut self, scene: &Scene, path: PathBuf, name: &str) -> Result<(), AppError> {
        match self {
            BatchOut::Files { dpi, format, files } => {
                let (width, height, bytes) = write_image(scene, *dpi, *format, &path, name)?;
                files.push(BatchFile {
                    path,
                    width,
                    height,
                    pages: 1,
                    bytes,
                });
                Ok(())
            }
            BatchOut::Pdf { path, writer, size } => {
                if writer.is_none() {
                    let file = File::create(part_of(path)).map_err(io_error(path))?;
                    *writer = Some(Box::new(
                        PdfWriter::new(BufWriter::new(file)).map_err(render_error)?,
                    ));
                    *size = points(scene);
                }
                match writer.as_mut() {
                    Some(writer) => writer.page(scene).map_err(render_error),
                    None => Ok(()),
                }
            }
            BatchOut::Deck {
                path,
                dpi,
                deck,
                size,
            } => {
                let deck = match deck {
                    Some(deck) => deck,
                    None => {
                        let file = File::create(part_of(path)).map_err(io_error(path))?;
                        deck.insert(Box::new(
                            Deck::new(BufWriter::new(file), scene.width, scene.height).map_err(deck_error)?,
                        ))
                    }
                };
                let slide = deck
                    .add(
                        scene,
                        Options {
                            dpi: *dpi,
                            band_bytes: BAND_BYTES,
                        },
                        name,
                    )
                    .map_err(deck_error)?;
                if *size == (0, 0) {
                    *size = (slide.rendered.width, slide.rendered.height);
                }
                Ok(())
            }
        }
    }

    /// Ends the batch and gives the files written.
    fn finish(self) -> Result<Vec<BatchFile>, AppError> {
        match self {
            BatchOut::Files { files, .. } => Ok(files),
            BatchOut::Pdf { path, writer, size } => {
                let Some(writer) = writer else {
                    return Ok(Vec::new());
                };
                let part = part_of(&path);
                let io = io_error(&path);
                let pages = writer.pages();
                let finished = writer
                    .finish()
                    .map_err(render_error)
                    .and_then(|out| out.into_inner().map_err(|error| io(error.into_error())))
                    .and_then(|file| file.sync_all().map_err(&io))
                    .and_then(|()| fs::rename(&part, &path).map_err(&io));
                if let Err(error) = finished {
                    let _ = fs::remove_file(&part);
                    return Err(error);
                }
                let bytes = fs::metadata(&path).map_or(0, |meta| meta.len());
                Ok(vec![BatchFile {
                    bytes,
                    path: path.clone(),
                    width: size.0,
                    height: size.1,
                    pages,
                }])
            }
            BatchOut::Deck { path, deck, size, .. } => {
                let Some(deck) = deck else {
                    return Ok(Vec::new());
                };
                let part = part_of(&path);
                let io = io_error(&path);
                let pages = deck.slides();
                let finished = deck
                    .finish()
                    .map_err(deck_error)
                    .and_then(|out| out.into_inner().map_err(|error| io(error.into_error())))
                    .and_then(|file| file.sync_all().map_err(&io))
                    .and_then(|()| fs::rename(&part, &path).map_err(&io));
                if let Err(error) = finished {
                    let _ = fs::remove_file(&part);
                    return Err(error);
                }
                let bytes = fs::metadata(&path).map_or(0, |meta| meta.len());
                Ok(vec![BatchFile {
                    bytes,
                    path: path.clone(),
                    width: size.0,
                    height: size.1,
                    pages,
                }])
            }
        }
    }

    /// Takes away a PDF or deck begun but not finished.
    fn abandon(self) {
        match self {
            BatchOut::Pdf {
                path,
                writer: Some(writer),
                ..
            } => {
                drop(writer);
                let _ = fs::remove_file(part_of(&path));
            }
            BatchOut::Deck {
                path,
                deck: Some(deck),
                ..
            } => {
                drop(deck);
                let _ = fs::remove_file(part_of(&path));
            }
            _ => {}
        }
    }
}

/// Every layout of the workspace by id.
pub(crate) fn stored(open: &Open) -> Result<BTreeMap<u64, LayoutRecord>, AppError> {
    let mut layouts = BTreeMap::new();
    let mut bad = None;
    open.file.for_each(LAYOUT_KIND, |id, bytes| {
        match (id.parse::<u64>(), serde_json::from_slice::<LayoutRecord>(bytes)) {
            (Ok(id), Ok(record)) => {
                layouts.insert(id, record);
            }
            _ => bad = Some(id.to_owned()),
        }
    })?;
    match bad {
        Some(id) => Err(AppError::new(
            "damaged",
            format!("The workspace holds a layout {id} that this FlowGo cannot read."),
        )),
        None => Ok(layouts),
    }
}

fn rows(open: &Open) -> Result<Vec<LayoutRow>, AppError> {
    Ok(stored(open)?
        .into_iter()
        .map(|(id, layout)| LayoutRow { id, layout })
        .collect())
}

fn put(edit: &mut Edit<'_>, id: u64, record: &LayoutRecord) -> Result<(), CommandError> {
    edit.put(LAYOUT_KIND, &id.to_string(), &serde_json::to_vec(record)?)?;
    Ok(())
}

fn no_layout(id: u64) -> AppError {
    AppError::not_found(format!("The workspace has no layout {id}."))
}

fn layout_report(open: &Open, step: Option<Step>) -> Result<LayoutReport, AppError> {
    let mut ids: Vec<u64> = step
        .iter()
        .flat_map(|step| &step.changes)
        .filter(|c| c.kind == LAYOUT_KIND && c.effect == Effect::Created)
        .filter_map(|c| c.id.parse().ok())
        .collect();
    ids.sort_unstable();
    Ok(LayoutReport {
        done: step.is_some(),
        label: step.map(|s| s.label),
        ids,
        layouts: rows(open)?,
        state: open.state()?,
    })
}

/// A layout ready to store: its name trimmed, and checked.
fn checked(mut record: LayoutRecord) -> Result<LayoutRecord, AppError> {
    record.v = 1;
    record.name = record.name.trim().to_owned();
    record.check().map_err(|error| AppError::invalid(error.0))?;
    Ok(record)
}

pub(crate) fn render_error(error: RenderError) -> AppError {
    match error {
        RenderError::Size(why) => AppError::invalid(why),
        RenderError::Io(error) => AppError::new("io", format!("The image could not be written: {error}.")),
        RenderError::Encode(why) => AppError::internal(why),
    }
}

fn axis_scene(axis: &Axis) -> AxisScene {
    AxisScene {
        title: match &axis.label {
            Some(label) if !label.is_empty() && *label != axis.name => format!("{} :: {label}", axis.name),
            _ => axis.name.clone(),
        },
        ticks: axis
            .ticks
            .iter()
            .map(|tick| TickScene {
                at: tick.at,
                label: tick.label.clone(),
            })
            .collect(),
    }
}

impl Session {
    /// The workspace's layouts, in the order they were made.
    pub fn layouts(&self) -> Result<Vec<LayoutRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        rows(open)
    }

    /// Makes an empty layout, as one step of undo.
    pub fn create_layout(&self, arguments: CreateLayout) -> Result<LayoutReport, AppError> {
        self.create_filled_layout(arguments, Page::default(), Vec::new())
    }

    /// Makes a layout with these items on its page, as one step of undo.
    pub(crate) fn create_filled_layout(
        &self,
        arguments: CreateLayout,
        page: Page,
        items: Vec<Item>,
    ) -> Result<LayoutReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let existing = stored(open)?;
        let name = match arguments.name {
            Some(name) => name,
            None => (existing.len() + 1..)
                .map(|number| format!("Layout {number}"))
                .find(|name| existing.values().all(|layout| layout.name != *name))
                .unwrap_or_else(|| "Layout".to_owned()),
        };
        let record = checked(LayoutRecord {
            page,
            items,
            ..LayoutRecord::new(&name)
        })?;
        let label = format!("Create layout {}", record.name);
        let step = run(open, |file| {
            file.edit("layout.create", &label, |edit| {
                let id = edit.new_id();
                put(edit, id, &record)
            })
        })?;
        layout_report(open, step)
    }

    /// Stores a layout again as the interface sends it, as one step of undo.
    pub fn update_layout(&self, arguments: UpdateLayout) -> Result<LayoutReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let id = arguments.id;
        let before = stored(open)?.remove(&id).ok_or_else(|| no_layout(id))?;
        let record = checked(arguments.layout)?;
        if record == before {
            return layout_report(open, None);
        }
        let label = arguments
            .label
            .map(|label| label.trim().chars().take(80).collect::<String>())
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| format!("Change layout {}", record.name));
        let step = run(open, |file| {
            file.edit("layout.update", &label, |edit| put(edit, id, &record))
        })?;
        layout_report(open, step)
    }

    /// Removes a layout, as one step of undo.
    pub fn remove_layout(&self, arguments: &LayoutArgs) -> Result<LayoutReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let id = arguments.id;
        let record = stored(open)?.remove(&id).ok_or_else(|| no_layout(id))?;
        let label = format!("Remove layout {}", record.name);
        let step = run(open, |file| {
            file.edit("layout.remove", &label, |edit| {
                edit.delete(LAYOUT_KIND, &id.to_string())?;
                Ok(())
            })
        })?;
        layout_report(open, step)
    }

    fn layout(&self, id: u64) -> Result<LayoutRecord, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        stored(open)?.remove(&id).ok_or_else(|| no_layout(id))
    }

    /// One plot with its data counted. What cannot be drawn is added to
    /// `warnings`.
    pub(crate) fn plot_scene(
        &self,
        plot: &PlotItem,
        data: &mut PageData,
        warnings: &mut Vec<String>,
    ) -> PlotScene {
        let density = plot.y_param.is_some();
        let mut x_axis: Option<Axis> = None;
        let mut y_axis: Option<Axis> = None;
        let mut layers = Vec::new();
        let mut note = None;
        // A density plot shows one population: its first layer.
        let shown = drawn_layers(plot);
        if density && plot.layers.len() > 1 {
            warnings.push(format!(
                "A plot of {} against {} shows its first population only.",
                plot.x_param,
                plot.y_param.as_deref().unwrap_or_default()
            ));
        }
        for layer in &plot.layers[..shown] {
            let color = parse_color(&layer.color).unwrap_or([0, 0, 0]);
            let empty = |label: String| LayerScene {
                label,
                color,
                events: 0,
                counts: Vec::new(),
            };
            let Some(sample) = data.sample(self, layer.sample) else {
                warnings.push("A layer's sample is no longer in the workspace.".to_owned());
                layers.push(empty(
                    layer
                        .label
                        .clone()
                        .unwrap_or_else(|| "(sample removed)".to_owned()),
                ));
                continue;
            };
            let population = match layer.population {
                None => None,
                Some(id) => {
                    let name = sample.def.as_ref().and_then(|def| {
                        def.populations()
                            .find(|(other, _)| other.0 == id)
                            .map(|(_, stored)| stored.name.clone())
                    });
                    match name {
                        Some(name) => Some(name),
                        None => {
                            warnings.push(format!(
                                "A population shown for {} is no longer in its gates.",
                                sample.record.name
                            ));
                            layers.push(empty(
                                layer
                                    .label
                                    .clone()
                                    .unwrap_or_else(|| format!("{} / (gate removed)", sample.record.name)),
                            ));
                            continue;
                        }
                    }
                }
            };
            let label = layer.label.clone().unwrap_or_else(|| match &population {
                Some(population) => format!("{} / {population}", sample.record.name),
                None => sample.record.name.clone(),
            });
            let position = |name: &str| sample.position(name);
            let (Some(x_at), y_at) = (position(&plot.x_param), plot.y_param.as_deref().map(position)) else {
                warnings.push(format!(
                    "{} has no parameter {}.",
                    sample.record.name, plot.x_param
                ));
                layers.push(empty(label));
                continue;
            };
            let y_at = match y_at {
                Some(None) => {
                    warnings.push(format!(
                        "{} has no parameter {}.",
                        sample.record.name,
                        plot.y_param.as_deref().unwrap_or_default()
                    ));
                    layers.push(empty(label));
                    continue;
                }
                Some(Some(y_at)) => Some(y_at),
                None => None,
            };
            let request = Request {
                sample: layer.sample,
                population: layer.population,
                x: x_at,
                y: y_at,
                bins: plot_bins(plot),
            };
            match data.counted(self, &sample, &request) {
                Ok(counted) => {
                    match &x_axis {
                        Some(first) if first.min != counted.x.min || first.max != counted.x.max => {
                            warnings.push(format!(
                                "{} is on another scale in {} than in the plot's first layer, so their curves do not line up.",
                                plot.x_param, sample.record.name
                            ));
                        }
                        Some(_) => {}
                        None => x_axis = Some(counted.x.clone()),
                    }
                    if y_axis.is_none() {
                        y_axis.clone_from(&counted.y);
                    }
                    layers.push(LayerScene {
                        label,
                        color,
                        events: counted.counts.shown,
                        counts: counted.counts.counts.clone(),
                    });
                }
                Err(error) => {
                    warnings.push(format!(
                        "{} could not be drawn. {}",
                        sample.record.name, error.message
                    ));
                    layers.push(empty(label));
                }
            }
        }
        if plot.layers.is_empty() {
            note = Some("No populations yet".to_owned());
        } else if x_axis.is_none() {
            note = Some("Nothing to draw".to_owned());
        }
        let x_axis_drawn = x_axis.is_some();
        let x_axis = x_axis.as_ref().map_or_else(
            || AxisScene {
                title: plot.x_param.clone(),
                ticks: Vec::new(),
            },
            axis_scene,
        );
        let body = match (density, layers.first()) {
            (true, Some(layer)) if layer.counts.len() == (DENSITY_BINS * DENSITY_BINS) as usize => {
                Body::Density {
                    layer: layer.clone(),
                    bins: DENSITY_BINS as usize,
                    y: y_axis.as_ref().map_or_else(AxisScene::default, axis_scene),
                }
            }
            (true, _) => Body::Density {
                layer: LayerScene {
                    label: layers
                        .first()
                        .map(|layer| layer.label.clone())
                        .unwrap_or_default(),
                    color: [0, 0, 0],
                    events: 0,
                    counts: Vec::new(),
                },
                bins: 0,
                y: AxisScene {
                    title: plot.y_param.clone().unwrap_or_default(),
                    ticks: Vec::new(),
                },
            },
            (false, _) => Body::Histograms {
                layers,
                mode: plot.y_mode,
            },
        };
        let outlines = if plot.gates && x_axis_drawn {
            self.plot_gates(plot, shown, data)
        } else {
            Vec::new()
        };
        PlotScene {
            x: plot.x,
            y: plot.y,
            width: plot.width,
            height: plot.height,
            x_axis,
            body,
            legend: plot.legend,
            outlines,
            note,
        }
    }

    /// A layout with the data of every layer counted, and what was left out.
    pub fn layout_scene(&self, layout: &LayoutRecord) -> (Scene, Vec<String>) {
        let threads = self.reading_threads(self.most_events(layout));
        self.with_last_page(|last| {
            let mut data = self.page_data(layout, last, threads);
            let done = self.scene_of(layout, &mut data);
            (data, done)
        })
    }

    /// A layout's page made from its data.
    fn scene_of(&self, layout: &LayoutRecord, data: &mut PageData) -> (Scene, Vec<String>) {
        let mut warnings = Vec::new();
        let items = layout
            .items
            .iter()
            .map(|item| match &item.kind {
                ItemKind::Plot(plot) => SceneItem::Plot(self.plot_scene(plot, data, &mut warnings)),
                ItemKind::Text(text) => SceneItem::Text(TextScene {
                    x: text.x,
                    y: text.y,
                    text: text.text.clone(),
                    size: text.size,
                    width: text.width,
                    height: text.height,
                    color: text.color.as_deref().and_then(parse_color).unwrap_or([0, 0, 0]),
                    border: text.border.as_deref().and_then(parse_color),
                }),
            })
            .collect();
        warnings.dedup();
        (
            Scene {
                width: layout.page.width,
                height: layout.page.height,
                items,
            },
            warnings,
        )
    }

    /// The picture of a layout for the editor: a frame whose data is a PNG
    /// and whose header has its `width`, `height` and `warnings`, and how many
    /// plots have gates drawn on them (`plots_with_gates`).
    pub fn render_layout(&self, arguments: &RenderArgs) -> Result<Frame, AppError> {
        let layout = self.layout(arguments.id)?;
        let scale = arguments.scale.unwrap_or(PREVIEW_SCALE);
        if !(scale.is_finite() && (0.25..=4.0).contains(&scale)) {
            return Err(AppError::invalid(
                "A layout's picture is drawn at 0.25 to 4 pixels per point.",
            ));
        }
        let layout = match arguments.sample {
            Some(sample) => {
                let target = self.sampled(sample)?;
                Session::iterated(&layout, &target, &self.templates(&layout))
            }
            None => (layout, Vec::new()),
        };
        let (scene, mut warnings) = self.layout_scene(&layout.0);
        warnings.splice(0..0, layout.1);
        let gated = scene
            .items
            .iter()
            .filter(|item| matches!(item, SceneItem::Plot(plot) if !plot.outlines.is_empty()))
            .count();
        let mut data = Vec::new();
        let done = render_png(
            &scene,
            Options {
                dpi: 72.0 * scale,
                band_bytes: BAND_BYTES,
            },
            &mut data,
        )
        .map_err(render_error)?;
        Ok(Frame {
            header: serde_json::json!({
                "kind": "png",
                "layout": arguments.id,
                "width": done.width,
                "height": done.height,
                "plots_with_gates": gated,
                "warnings": warnings,
            }),
            data,
        })
    }

    /// Writes a layout to a PNG, SVG or PDF file.
    pub fn export_layout(&self, arguments: &ExportArgs) -> Result<ExportReport, AppError> {
        let layout = self.layout(arguments.id)?;
        let dpi = checked_dpi(arguments.dpi)?;
        let (path, format) = checked_path(&arguments.path)?;
        let (scene, warnings) = self.layout_scene(&layout);
        let (width, height, bytes) = write_image(&scene, dpi, format, &path, &layout.name)?;
        Ok(ExportReport {
            bytes,
            path,
            format,
            width,
            height,
            warnings,
        })
    }

    /// The samples a layout's layers name, whose populations and names a
    /// batch looks for on its pages.
    pub(crate) fn templates(&self, layout: &LayoutRecord) -> BTreeMap<u64, Sampled> {
        let mut templates = BTreeMap::new();
        for item in &layout.items {
            let ItemKind::Plot(plot) = &item.kind else {
                continue;
            };
            for layer in &plot.layers {
                if !templates.contains_key(&layer.sample)
                    && let Ok(sample) = self.sampled(layer.sample)
                {
                    templates.insert(layer.sample, sample);
                }
            }
        }
        templates
    }

    /// The layout as a batch shows it for one sample: every layer that is
    /// not a control is on `target`, with the population that has the same
    /// path of names there. A plot's title that is the name of the sample it
    /// shows becomes the name of `target`. `templates` holds the layout's
    /// own samples. A layer whose population `target` lacks is left
    /// out of the page and named in the second result.
    pub(crate) fn iterated(
        layout: &LayoutRecord,
        target: &Sampled,
        templates: &BTreeMap<u64, Sampled>,
    ) -> (LayoutRecord, Vec<String>) {
        let mut missing = Vec::new();
        let mut page = layout.clone();
        // The title of each plot in the words of a sample's name, and in
        // those of the target's.
        let mut names: BTreeMap<String, String> = BTreeMap::new();
        for item in &layout.items {
            if let ItemKind::Plot(plot) = &item.kind
                && let Some(layer) = plot.layers.iter().find(|layer| !layer.control)
                && let Some(own) = templates.get(&layer.sample)
            {
                let of = |sample: &SampleRecord| page_titles::title(&sample.name, sample.well(), plot.width);
                names.insert(of(&own.record), of(&target.record));
            }
        }
        for item in &mut page.items {
            if let ItemKind::Text(text) = &mut item.kind
                && let Some(name) = names.get(&text.text)
            {
                text.text.clone_from(name);
            }
        }
        for item in &mut page.items {
            let ItemKind::Plot(plot) = &mut item.kind else {
                continue;
            };
            plot.layers.retain_mut(|layer| {
                if layer.control || layer.sample == target.id {
                    return true;
                }
                if let Some(population) = layer.population {
                    let path = templates
                        .get(&layer.sample)
                        .and_then(|template| name_path(template, population));
                    match path.as_ref().and_then(|path| at_name_path(target, path)) {
                        Some(found) => layer.population = Some(found),
                        None => {
                            missing.push(match path {
                                Some(path) => format!(
                                    "{} has no population {}, which the layout shows.",
                                    target.record.name,
                                    path.join("/")
                                ),
                                None => "A population the layout shows is no longer in its sample's gates."
                                    .to_owned(),
                            });
                            return false;
                        }
                    }
                }
                layer.sample = target.id;
                true
            });
        }
        (page, missing)
    }

    /// The files a batch over these samples would replace. A grid's number
    /// of sheets is known only once it is drawn, so every file named like
    /// one of its sheets counts.
    pub(crate) fn batch_replaces(
        &self,
        path: &Path,
        arrange: Arrange,
        samples: &[SampleRow],
    ) -> Result<Vec<PathBuf>, AppError> {
        let (path, format) = checked_path(path)?;
        if format.one_file() {
            return Ok(path.exists().then_some(path).into_iter().collect());
        }
        if arrange == Arrange::Pages {
            return Ok(samples
                .iter()
                .enumerate()
                .map(|(at, row)| page_path(&path, at + 1, samples.len(), &row.name))
                .filter(|path| path.exists())
                .collect());
        }
        let sheet = |file: &Path| {
            file.file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.rsplit_once('-'))
                .is_some_and(|(_, number)| {
                    !number.is_empty()
                        && number.bytes().all(|byte| byte.is_ascii_digit())
                        && file.file_name() == numbered(&path, number).file_name()
                })
        };
        let folder = path.parent().filter(|folder| !folder.as_os_str().is_empty());
        let mut found: Vec<PathBuf> = fs::read_dir(folder.unwrap_or(Path::new(".")))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|file| sheet(file) || file.file_name() == path.file_name())
            .collect();
        found.sort();
        Ok(found)
    }

    /// Repeats a layout over the samples of a group, or over those named, and writes the result
    /// as PNG or SVG files, or as the pages of one PDF: a page per sample,
    /// or sheets of tiles.
    ///
    /// A few pages (or one sheet) are counted at a time, drawn and written
    /// before the next are begun, so the batch takes the memory of their
    /// bins and one band of pixels, however many samples the group has.
    pub fn batch_layout(&self, arguments: &BatchArgs) -> Result<BatchReport, AppError> {
        let layout = self.layout(arguments.id)?;
        let dpi = checked_dpi(arguments.dpi)?;
        let (path, format) = checked_path(&arguments.path)?;
        let columns = arguments.columns.unwrap_or(1);
        if !(1..=24).contains(&columns) {
            return Err(AppError::invalid("A grid has 1 to 24 tiles in a row."));
        }
        let members = match (arguments.group, &arguments.samples) {
            (Some(id), None) => {
                let group = self
                    .groups()?
                    .into_iter()
                    .find(|group| group.id == id)
                    .ok_or_else(|| AppError::not_found(format!("The workspace has no group {id}.")))?;
                if group.members.is_empty() {
                    return Err(AppError::invalid(format!(
                        "The group {} has no samples to repeat the layout over.",
                        group.name
                    )));
                }
                group.members
            }
            (None, Some(samples)) if !samples.is_empty() => samples.clone(),
            _ => {
                return Err(AppError::invalid(
                    "Say what to repeat the layout over: a group or a list of samples.",
                ));
            }
        };
        if !layout.items.iter().any(|item| match &item.kind {
            ItemKind::Plot(plot) => plot.layers.iter().any(|layer| !layer.control),
            ItemKind::Text(_) => false,
        }) {
            return Err(AppError::invalid(
                "The layout has no layer to repeat: add a plot with a population that is not a control.",
            ));
        }

        let templates = self.templates(&layout);
        let mut warnings: Vec<String> = Vec::new();
        let mut warn = |new: Vec<String>| {
            for warning in new {
                if warnings.len() < BATCH_WARNINGS && !warnings.contains(&warning) {
                    warnings.push(warning);
                }
            }
        };
        let mut out = BatchOut::new(dpi, format, &path);
        let threads = self.reading_threads(self.most_events_of(&layout, &members));
        // The pages of a few samples at a time, each made on a thread of
        // its own, in the order of the samples.
        let mut pages_of = |samples: &[u64]| -> Result<Vec<(String, Scene)>, AppError> {
            let made = spread_out(samples, threads, |sample| {
                let target = self.sampled(*sample)?;
                let (page, missing) = Session::iterated(&layout, &target, &templates);
                let mut data = self.page_data(&page, PageData::default(), 1);
                let (scene, new) = self.scene_of(&page, &mut data);
                Ok::<_, AppError>((target.record.name.clone(), scene, missing, new))
            });
            made.into_iter()
                .map(|page| {
                    let (name, scene, missing, new) = page?;
                    warn(missing);
                    warn(new);
                    Ok((name, scene))
                })
                .collect()
        };
        let mut drawn = || -> Result<(), AppError> {
            match arguments.arrange {
                Arrange::Pages => {
                    let mut at = 0;
                    for samples in members.chunks(threads) {
                        for (name, scene) in pages_of(samples)? {
                            at += 1;
                            out.page(&scene, page_path(&path, at, members.len(), &name), &name)?;
                        }
                    }
                }
                Arrange::Grid => {
                    // The tile is measured on the first sample's page; every
                    // page has the same items in the same places.
                    let [left, top, right, bottom] = pages_of(&members[..1])?
                        .first()
                        .and_then(|(_, first)| extent(first))
                        .ok_or_else(|| AppError::invalid("The layout has nothing on its page to draw."))?;
                    let (tile_width, tile_height) = (right - left, bottom - top);
                    let tallest = if format.vector() {
                        MAX_POINTS
                    } else {
                        f64::from(MAX_PIXELS) * 72.0 / dpi
                    };
                    let rows_per_sheet = ((tallest / tile_height).floor() as usize).max(1);
                    let per_sheet = rows_per_sheet * columns as usize;
                    let sheets = members.len().div_ceil(per_sheet);
                    for (sheet, members) in members.chunks(per_sheet).enumerate() {
                        let rows = members.len().div_ceil(columns as usize);
                        let mut scene = Scene {
                            width: tile_width * f64::from(columns.min(members.len() as u32)),
                            height: tile_height * rows as f64,
                            items: Vec::new(),
                        };
                        for (at, (_, page)) in pages_of(members)?.into_iter().enumerate() {
                            let (column, row) = (at % columns as usize, at / columns as usize);
                            scene.items.extend(moved(
                                page.items,
                                tile_width * column as f64 - left,
                                tile_height * row as f64 - top,
                            ));
                        }
                        let target = if sheets == 1 || format.one_file() {
                            path.clone()
                        } else {
                            numbered(&path, &format!("{:0w$}", sheet + 1, w = sheets.to_string().len()))
                        };
                        out.page(&scene, target, &format!("Sheet {}", sheet + 1))?;
                    }
                }
            }
            Ok(())
        };
        if let Err(error) = drawn() {
            out.abandon();
            return Err(error);
        }
        Ok(BatchReport {
            format,
            files: out.finish()?,
            samples: members.len(),
            warnings,
        })
    }
}
