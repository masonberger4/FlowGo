//! Layouts: pages of plots and overlays, and their export to PNG.
//!
//! A layout is stored in the journal under [`LAYOUT_KIND`] as one small
//! JSON object ([`LayoutRecord`]), so creating, changing and removing one
//! are steps of undo. A plot's layer names a sample and a population; the
//! data is counted when the page is drawn and is never stored.
//!
//! Drawing is done by `flowgo-layout`. This module fills in the data: for
//! each layer it counts the population into bins, one layer at a time and
//! through the event cache, so a page of many overlays holds only the bins
//! of its layers, a few kilobytes each, whatever the size of the samples.
//! The image is written band by band, so its resolution does not change the
//! memory an export takes either.
//!
//! A layer whose sample, population or parameter is gone does not stop the
//! page: the rest is drawn and the reply lists what was left out.
//!
//! Not here yet: layouts are not read from or written to FlowJo workspaces,
//! and there is no batch over a group.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use flowgo_journal::{CommandError, Edit, Effect, Step};
use flowgo_layout::model::parse_color;
use flowgo_layout::{
    AxisScene, Body, ItemKind, LayerScene, LayoutRecord, Options, PlotItem, PlotScene, RenderError, Scene,
    SceneItem, TextScene, TickScene, render_png,
};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::error::AppError;
use crate::plot::{Axis, Frame};
use crate::session::{Open, Session, WorkspaceState, run};

/// The journal kind of a layout object.
pub const LAYOUT_KIND: &str = "layout";

/// The bins along the axis of a layout's histogram.
const HISTOGRAM_BINS: u32 = 256;
/// The bins along each axis of a layout's density plot.
const DENSITY_BINS: u32 = 128;
/// The dots per inch an export has when none is asked for.
const EXPORT_DPI: f64 = 300.0;
/// The range of dots per inch an export may have.
const DPI_RANGE: std::ops::RangeInclusive<f64> = 36.0..=1200.0;
/// The pixels per point of the editor's picture when none is asked for.
const PREVIEW_SCALE: f64 = 1.5;
/// The memory one band of an image may take while it is drawn.
const BAND_BYTES: usize = 8 << 20;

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
}

/// The arguments of `layouts.export`.
#[derive(Debug, Deserialize)]
pub struct ExportArgs {
    /// The layout.
    pub id: u64,
    /// The file to write. `.png` is added when it has no extension.
    pub path: PathBuf,
    /// Dots per inch, 36 to 1200. 300 when left out.
    #[serde(default)]
    pub dpi: Option<f64>,
}

/// The reply of `layouts.export`.
#[derive(Debug, Clone, Serialize)]
pub struct ExportReport {
    /// The file written.
    pub path: PathBuf,
    /// The image's width in pixels.
    pub width: u32,
    /// The image's height in pixels.
    pub height: u32,
    /// The file's size in bytes.
    pub bytes: u64,
    /// What was left out of the page and why, one sentence each.
    pub warnings: Vec<String>,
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

fn render_error(error: RenderError) -> AppError {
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
        let record = checked(LayoutRecord::new(&name))?;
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
    fn plot_scene(
        &self,
        plot: &PlotItem,
        samples: &mut BTreeMap<u64, Option<Sampled>>,
        warnings: &mut Vec<String>,
    ) -> PlotScene {
        let density = plot.y_param.is_some();
        let mut x_axis: Option<Axis> = None;
        let mut y_axis: Option<Axis> = None;
        let mut layers = Vec::new();
        let mut note = None;
        // A density plot shows one population: its first layer.
        let shown = if density {
            plot.layers.len().min(1)
        } else {
            plot.layers.len()
        };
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
            let sample = samples
                .entry(layer.sample)
                .or_insert_with(|| self.sampled(layer.sample).ok());
            let Some(sample) = sample.as_ref() else {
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
            let bins = if density { DENSITY_BINS } else { HISTOGRAM_BINS };
            match self.plot_counts(sample, x_at, y_at, layer.population, Some(bins)) {
                Ok(counted) => {
                    match &x_axis {
                        Some(first) if first.min != counted.x.min || first.max != counted.x.max => {
                            warnings.push(format!(
                                "{} is on another scale in {} than in the plot's first layer, so their curves do not line up.",
                                plot.x_param, sample.record.name
                            ));
                        }
                        Some(_) => {}
                        None => x_axis = Some(counted.x),
                    }
                    if y_axis.is_none() {
                        y_axis = counted.y;
                    }
                    layers.push(LayerScene {
                        label,
                        color,
                        events: counted.counts.shown,
                        counts: counted.counts.counts,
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
        PlotScene {
            x: plot.x,
            y: plot.y,
            width: plot.width,
            height: plot.height,
            x_axis,
            body,
            legend: plot.legend,
            note,
        }
    }

    /// A layout with the data of every layer counted, and what was left out.
    pub fn layout_scene(&self, layout: &LayoutRecord) -> (Scene, Vec<String>) {
        let mut warnings = Vec::new();
        let mut samples = BTreeMap::new();
        let items = layout
            .items
            .iter()
            .map(|item| match &item.kind {
                ItemKind::Plot(plot) => SceneItem::Plot(self.plot_scene(plot, &mut samples, &mut warnings)),
                ItemKind::Text(text) => SceneItem::Text(TextScene {
                    x: text.x,
                    y: text.y,
                    text: text.text.clone(),
                    size: text.size,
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
    /// and whose header has its `width`, `height` and `warnings`.
    pub fn render_layout(&self, arguments: &RenderArgs) -> Result<Frame, AppError> {
        let layout = self.layout(arguments.id)?;
        let scale = arguments.scale.unwrap_or(PREVIEW_SCALE);
        if !(scale.is_finite() && (0.25..=4.0).contains(&scale)) {
            return Err(AppError::invalid(
                "A layout's picture is drawn at 0.25 to 4 pixels per point.",
            ));
        }
        let (scene, warnings) = self.layout_scene(&layout);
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
                "warnings": warnings,
            }),
            data,
        })
    }

    /// Writes a layout to a PNG file.
    ///
    /// The image is written beside the target and moved into place when it
    /// is complete, so a failed export never leaves half a file under the
    /// name asked for.
    pub fn export_layout(&self, arguments: &ExportArgs) -> Result<ExportReport, AppError> {
        let layout = self.layout(arguments.id)?;
        let dpi = arguments.dpi.unwrap_or(EXPORT_DPI);
        if !(dpi.is_finite() && DPI_RANGE.contains(&dpi)) {
            return Err(AppError::invalid(format!(
                "An image has {} to {} dots per inch.",
                DPI_RANGE.start(),
                DPI_RANGE.end()
            )));
        }
        let mut path = arguments.path.clone();
        if path.as_os_str().is_empty() {
            return Err(AppError::invalid("The image needs a file name."));
        }
        if path.extension().is_none() {
            path.set_extension("png");
        }
        let (scene, warnings) = self.layout_scene(&layout);
        let mut part = path.clone().into_os_string();
        part.push(".part");
        let part = PathBuf::from(part);
        let io = |error: std::io::Error| {
            AppError::new("io", format!("{} could not be written: {error}.", path.display()))
        };
        let written = (|| -> Result<flowgo_layout::Rendered, AppError> {
            let mut out = BufWriter::new(File::create(&part).map_err(io)?);
            let done = render_png(
                &scene,
                Options {
                    dpi,
                    band_bytes: BAND_BYTES,
                },
                &mut out,
            )
            .map_err(render_error)?;
            out.flush().map_err(io)?;
            out.get_ref().sync_all().map_err(io)?;
            Ok(done)
        })();
        let done = match written {
            Ok(done) => done,
            Err(error) => {
                let _ = fs::remove_file(&part);
                return Err(error);
            }
        };
        if let Err(error) = fs::rename(&part, &path) {
            let _ = fs::remove_file(&part);
            return Err(io(error));
        }
        Ok(ExportReport {
            bytes: fs::metadata(&path).map_or(0, |meta| meta.len()),
            path,
            width: done.width,
            height: done.height,
            warnings,
        })
    }
}
