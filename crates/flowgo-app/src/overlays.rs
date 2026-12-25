//! Overlays by condition: a page with one overlay for each value of a
//! plate-map column, and in each a curve for every value of another.
//!
//! The samples say what they hold (see [`crate::platemap`]), so a whole plate
//! becomes a page in one step. A value has the same colour in every plot, and
//! the page has one key at its top instead of a legend under each plot.
//! Every well keeps a curve of its own: wells that hold the same share a
//! colour and are not added together, so that a well that differs from its
//! replicates is seen.

use std::collections::BTreeSet;

use flowgo_layout::{
    Item, ItemKind, Layer, MAX_LAYERS, PALETTE, PlotItem, Scene, SceneItem, TextItem, YMode, text_box_size,
};
use serde::{Deserialize, Serialize};

use crate::assistant::layouts::{MARGIN, MAX_PLOTS, Part, new_title, set_out, side, usual_columns};
use crate::conditions::{levels, some_of};
use crate::layout::{CreateLayout, LayoutReport, at_name_path};
use crate::page_titles;
use crate::tables::Problems;
use crate::{AppError, SampleRow, Session};

/// The most values that get a curve colour: more cannot be told apart.
const MAX_CURVES: usize = PALETTE.len();
/// The most plots beside each other, which a page has room for.
const MAX_ACROSS: usize = 24;
/// The colour of the control's curves, which no other curve has.
const CONTROL: &str = "#9a9a9a";
/// A curve of fewer events than this says little by its shape, and at a
/// percentage of its highest it looks like any other.
const FEW: u64 = 100;
/// The height of the key's letters, in points.
const KEY: f64 = 10.0;

/// The arguments of `layouts.overlays`.
#[derive(Debug, Clone, Deserialize)]
pub struct OverlayArgs {
    /// The samples to draw.
    pub samples: Vec<u64>,
    /// The keyword, such as `Stain`, whose values are the curves.
    pub curves: String,
    /// The keywords whose values are the plots. None gives one plot, one a
    /// plot per value, and two a row of plots for each value of the first
    /// with a column for each value of the second.
    #[serde(default)]
    pub plots: Vec<String>,
    /// The value of `curves` that marks the control. Its curves are grey and
    /// behind the others.
    #[serde(default)]
    pub control: Option<String>,
    /// The population by its path of names. Empty is all events.
    #[serde(default)]
    pub path: Vec<String>,
    /// The parameter along x, by its short name.
    pub x_param: String,
    /// What the y axis shows.
    #[serde(default)]
    pub y_mode: YMode,
    /// Whether the gates drawn out of the population are on the plots.
    #[serde(default)]
    pub gates: bool,
    /// The layout's name. Without one it says what is shown.
    #[serde(default)]
    pub name: Option<String>,
}

/// The answer of `layouts.overlays`.
#[derive(Debug, Serialize)]
pub struct OverlayReport {
    /// The new layout and the workspace after the step.
    #[serde(flatten)]
    pub report: LayoutReport,
    /// How many plots are on the page.
    pub plots: usize,
    /// The values that have a curve, in the order of the key.
    pub curves: Vec<String>,
    /// How many samples are drawn.
    pub drawn: usize,
    /// What was left out, and what the curves do not say, as sentences.
    pub notes: Vec<String>,
}

/// A sample with what it holds and the population it shows.
struct Drawn<'a> {
    row: &'a SampleRow,
    curve: String,
    plot: Vec<String>,
    population: Option<u64>,
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn plural(count: usize) -> String {
    if count == 1 {
        "1 sample".to_owned()
    } else {
        format!("{count} samples")
    }
}

/// The names of the keywords, trimmed and checked: the curves' first.
fn keywords(arguments: &OverlayArgs) -> Result<Vec<String>, AppError> {
    let by: Vec<String> = std::iter::once(&arguments.curves)
        .chain(&arguments.plots)
        .map(|name| name.trim().to_owned())
        .collect();
    if by.iter().any(String::is_empty) {
        return Err(AppError::invalid(
            "Say which plate-map column gives the curves, such as Stain.",
        ));
    }
    if by.len() > 3 {
        return Err(AppError::invalid("The plots go by at most two columns."));
    }
    for (at, name) in by.iter().enumerate() {
        if by[..at].iter().any(|other| same(other, name)) {
            return Err(AppError::invalid(format!(
                "{name} is named twice. The curves and the plots each go by another column."
            )));
        }
    }
    Ok(by)
}

/// The different values, in the order the tables by condition have.
fn values<'a>(all: impl Iterator<Item = &'a String>) -> Vec<String> {
    levels(all.map(|value| Some(value.clone())))
        .into_iter()
        .flatten()
        .collect()
}

/// The key: the column's name, and each value in the colour of its curves.
/// Gives the items and the height they take.
fn key(title: &str, curves: &[(String, String)], width: f64, mut id: u64) -> (Vec<Item>, f64) {
    let words = std::iter::once((format!("{title}:"), None)).chain(
        curves
            .iter()
            .map(|(value, color)| (value.clone(), Some(color.clone()))),
    );
    let (mut x, mut y, mut line) = (MARGIN, MARGIN, 0.0_f64);
    let mut items = Vec::new();
    for (text, color) in words {
        let [wide, tall] = text_box_size(&text, KEY, None, None);
        if x > MARGIN && x + wide > width - MARGIN {
            (x, y) = (MARGIN, y + line);
        }
        line = line.max(tall);
        items.push(Item {
            id,
            kind: ItemKind::Text(TextItem {
                x,
                y,
                text,
                size: KEY,
                width: None,
                height: None,
                color,
                border: None,
            }),
        });
        id += 1;
        x += wide;
    }
    (items, y + line - MARGIN)
}

/// The other things that wells of one curve differ in, which the page does
/// not show.
fn also_differ(drawn: &[Drawn<'_>], by: &[String]) -> Vec<String> {
    let names: BTreeSet<&String> = drawn.iter().flat_map(|well| well.row.labels.keys()).collect();
    names
        .into_iter()
        .filter(|name| !by.iter().any(|other| same(other, name)))
        .filter(|name| {
            drawn.iter().enumerate().any(|(at, well)| {
                drawn[..at].iter().any(|other| {
                    other.curve == well.curve
                        && other.plot == well.plot
                        && other.row.label(name) != well.row.label(name)
                })
            })
        })
        .cloned()
        .collect()
}

/// The curves of few events, by their plot's title and their label.
fn few_events(scene: &Scene) -> Vec<String> {
    let mut few = Vec::new();
    let mut title = "";
    for item in &scene.items {
        match item {
            SceneItem::Text(text) => title = &text.text,
            SceneItem::Plot(plot) => {
                for layer in plot.layers().iter().filter(|layer| layer.events < FEW) {
                    let words = [title, &layer.label].into_iter().filter(|word| !word.is_empty());
                    few.push(words.collect::<Vec<_>>().join(", "));
                }
            }
            _ => {}
        }
    }
    few
}

impl Session {
    /// Makes a layout of overlays by condition, as one step of undo.
    pub fn overlay_layout(&self, arguments: OverlayArgs) -> Result<OverlayReport, AppError> {
        let by = keywords(&arguments)?;
        let known = self.samples()?;
        let mut problems = Problems::default();
        let asked: BTreeSet<u64> = arguments.samples.iter().copied().collect();
        let rows: Vec<&SampleRow> = known.iter().filter(|row| asked.contains(&row.id)).collect();
        if rows.is_empty() {
            return Err(AppError::invalid("Pick the samples to draw."));
        }
        let ids: Vec<u64> = rows.iter().map(|row| row.id).collect();
        let (wells, _) = self.wells(&by, &ids, &mut problems);
        for (at, name) in by.iter().enumerate() {
            if wells.iter().all(|well| well.holds[at].is_none()) {
                return Err(AppError::invalid(format!(
                    "None of these samples has a value for {name}. Set what the wells hold with a plate map first."
                )));
            }
        }

        let mut parameter = None;
        let mut unknown = 0;
        let (mut drawn, mut without) = (Vec::new(), Vec::new());
        for row in &rows {
            let holds: Option<Vec<String>> = wells
                .iter()
                .find(|well| well.sample == row.id)
                .and_then(|well| well.holds.iter().cloned().collect());
            let Some(mut holds) = holds else {
                unknown += 1;
                continue;
            };
            let population = if arguments.path.is_empty() {
                None
            } else {
                let found = at_name_path(&self.sampled(row.id)?, &arguments.path);
                if found.is_none() {
                    without.push(row.name.clone());
                    continue;
                }
                found
            };
            if parameter.is_none() {
                parameter = self
                    .parameter_rows(row.id)?
                    .into_iter()
                    .find(|parameter| parameter.name == arguments.x_param);
            }
            let plot = holds.split_off(1);
            drawn.push(Drawn {
                row,
                curve: holds.remove(0),
                plot,
                population,
            });
        }
        let path = arguments.path.join("/");
        if drawn.is_empty() {
            return Err(if without.is_empty() {
                AppError::invalid(format!("No sample has a value for each of {}.", by.join(", ")))
            } else {
                AppError::not_found(format!("None of these samples has a population {path}."))
            });
        }
        let parameter = parameter.ok_or_else(|| {
            AppError::not_found(format!(
                "None of these samples has a parameter {}.",
                arguments.x_param
            ))
        })?;

        let curves = values(drawn.iter().map(|well| &well.curve));
        if curves.len() > MAX_CURVES {
            return Err(AppError::invalid(format!(
                "{} has {} values, and at most {MAX_CURVES} curves can be told apart by color. Pick fewer samples, or give {} a plot for each value.",
                by[0],
                curves.len(),
                by[0]
            )));
        }
        let control = match arguments.control.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(control) => Some(
                curves
                    .iter()
                    .find(|value| *value == control)
                    .or_else(|| curves.iter().find(|value| same(value, control)))
                    .cloned()
                    .ok_or_else(|| {
                        AppError::not_found(format!(
                            "No sample drawn has {control} as its {}. There are {}.",
                            by[0],
                            some_of(&curves)
                        ))
                    })?,
            ),
        };
        // The control comes first, so it is drawn behind the others.
        let mut palette = PALETTE.iter();
        let colored: Vec<(String, String)> = control
            .iter()
            .map(|value| (value.clone(), CONTROL.to_owned()))
            .chain(
                curves
                    .iter()
                    .filter(|value| Some(*value) != control.as_ref())
                    .zip(&mut palette)
                    .map(|(value, color)| (value.clone(), (*color).to_owned())),
            )
            .collect();

        // The plots: every value of the one column, or a table of two.
        let down = values(drawn.iter().filter_map(|well| well.plot.first()));
        let across = values(drawn.iter().filter_map(|well| well.plot.get(1)));
        let mut plots: Vec<(Vec<String>, (u32, u32))> = Vec::new();
        if across.len() < 2 {
            // A second column with one value would be a page one plot wide.
            let columns = usual_columns(down.len()) as usize;
            for at in 0..down.len().max(1) {
                let place = ((at / columns) as u32, (at % columns) as u32);
                plots.push((down.get(at).into_iter().chain(&across).cloned().collect(), place));
            }
        } else {
            for (row, first) in down.iter().enumerate() {
                for (column, second) in across.iter().enumerate() {
                    let holds = vec![first.clone(), second.clone()];
                    if drawn.iter().any(|well| well.plot == holds) {
                        plots.push((holds, (row as u32, column as u32)));
                    }
                }
            }
        }
        if plots.len() > MAX_PLOTS || across.len() > MAX_ACROSS {
            return Err(AppError::invalid(format!(
                "That makes {} plots, {} beside each other. A page has at most {MAX_PLOTS}, {MAX_ACROSS} beside each other. Pick fewer samples or another column.",
                plots.len(),
                across.len().max(usual_columns(plots.len()) as usize)
            )));
        }

        let width = side(1 + plots.iter().map(|(_, place)| place.1).max().unwrap_or(0));
        let (mut parts, mut places) = (Vec::new(), Vec::new());
        let mut no_control = 0;
        for (at, (holds, place)) in (0_u64..).zip(&plots) {
            let mut layers = Vec::new();
            for (value, color) in &colored {
                let wells: Vec<&Drawn<'_>> = drawn
                    .iter()
                    .filter(|well| well.plot == *holds && well.curve == *value)
                    .collect();
                no_control += usize::from(wells.is_empty() && Some(value) == control.as_ref());
                for well in &wells {
                    layers.push(Layer {
                        sample: well.row.id,
                        population: well.population,
                        color: color.clone(),
                        label: Some(match (&well.row.well, wells.len()) {
                            (_, 1) => value.clone(),
                            (Some(place), _) => format!("{value} ({place})"),
                            (None, _) => format!("{value} ({})", well.row.name),
                        }),
                        control: false,
                    });
                }
            }
            if layers.len() > MAX_LAYERS {
                return Err(AppError::invalid(format!(
                    "One plot would have {} curves, and at most {MAX_LAYERS} fit. Pick fewer samples, or give the plots another column.",
                    layers.len()
                )));
            }
            let Some(first) = drawn.iter().find(|well| well.plot == *holds) else {
                continue;
            };
            let mut title = new_title();
            title.text = page_titles::title(&holds.join(", "), None, width);
            parts.push(Part {
                title: (2 * at + 1, title),
                named: false,
                id: 2 * at + 2,
                plot: PlotItem {
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                    x_param: arguments.x_param.clone(),
                    y_param: None,
                    y_mode: arguments.y_mode,
                    legend: false,
                    gates: arguments.gates,
                    layers,
                },
                row: first.row.clone(),
            });
            places.push(*place);
        }
        let count = parts.len();
        let titles: BTreeSet<&String> = parts.iter().map(|part| &part.title.1.text).collect();
        if titles.len() < count {
            problems.add(
                "Some titles are too long and read the same once cut. Shorter values in the plate map tell the plots apart."
                    .to_owned(),
            );
        }
        let (mut page, mut items) = set_out(parts, &places);
        items.retain(|item| !matches!(&item.kind, ItemKind::Text(text) if text.text.is_empty()));
        let (key, tall) = key(&by[0], &colored, page.width, 2 * count as u64 + 1);
        for item in &mut items {
            match &mut item.kind {
                ItemKind::Plot(plot) => plot.y += tall,
                ItemKind::Text(text) => text.y += tall,
            }
        }
        let bottom = items.iter().filter_map(|item| match &item.kind {
            ItemKind::Plot(plot) => Some(plot.y + plot.height + 2.0 * MARGIN),
            ItemKind::Text(_) => None,
        });
        page.height = bottom.fold(page.height, f64::max);
        items.extend(key);

        if unknown > 0 {
            problems.add(format!(
                "{} without a value for {} left out.",
                plural(unknown),
                by.join(" or ")
            ));
        }
        if !without.is_empty() {
            problems.add(format!(
                "{} without the population {path} left out: {}.",
                plural(without.len()),
                some_of(&without)
            ));
        }
        if let (Some(control), true) = (&control, no_control > 0) {
            problems.add(format!(
                "{no_control} of the {count} plots have no {control} to compare with."
            ));
        }
        let differ = also_differ(&drawn, &by);
        if !differ.is_empty() {
            problems.add(format!(
                "Curves of one color in a plot also differ in {}, which the page does not show.",
                differ.join(", ")
            ));
        }

        let shown = parameter.label.unwrap_or(parameter.name);
        let name = arguments
            .name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| {
                let mut name = format!("{} by {}", shown.trim(), by[0]);
                if by.len() > 1 {
                    name = format!("{name} for each {}", by[1..].join(" and "));
                }
                name.chars().take(200).collect()
            });
        let report = self.create_filled_layout(CreateLayout { name: Some(name) }, page, items)?;
        let made = report.ids.first().copied();
        if let Some(row) = report.layouts.iter().find(|row| Some(row.id) == made) {
            // The counts are kept for the picture that is asked for next.
            let few = few_events(&self.layout_scene(&row.layout).0);
            if !few.is_empty() {
                problems.add(format!(
                    "{} of the {} curves {} of fewer than {FEW} events, so the shape says little: {}.",
                    few.len(),
                    drawn.len(),
                    if few.len() == 1 { "is" } else { "are" },
                    some_of(&few)
                ));
            }
        }
        Ok(OverlayReport {
            report,
            plots: count,
            curves: colored.into_iter().map(|(value, _)| value).collect(),
            drawn: drawn.len(),
            notes: problems.finish(),
        })
    }
}
