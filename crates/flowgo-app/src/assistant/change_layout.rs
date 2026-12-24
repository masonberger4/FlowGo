//! The tools that change a layout and repeat one over many samples.
//!
//! As with `make_layout`, an agent says what a page shows and FlowGo sets
//! the places. A page that still stands as FlowGo set it out is set out
//! again when plots come or go. On one a person arranged, nothing moves
//! unless the agent asks for an arrangement.

use std::collections::{BTreeMap, BTreeSet};

use flowgo_layout::{Item, ItemKind, Layer, LayoutRecord, PALETTE, PlotItem, YMode};
use serde_json::{Map, Value, json};

use super::layouts::{
    MAX_OVERLAY, MAX_PLOTS, Part, columns_of, new_title, parameter, places, set_out, usual_columns,
    with_population,
};
use super::plates::{shortened, text_of};
use super::steps::{paths, picked};
use super::tools::HELD;
use crate::layout::{Arrange as Repeat, BatchArgs, UpdateLayout, checked_dpi};
use crate::page_titles::{title, titles};
use crate::{AppError, SampleRow, Session};

/// The word for no y parameter.
const NONE: &str = "none";
/// The words for no population.
const ALL_EVENTS: &str = "all events";

/// The populations of the samples asked for so far, by id.
struct Paths<'a> {
    session: &'a Session,
    known: BTreeMap<u64, BTreeMap<u64, String>>,
}

impl<'a> Paths<'a> {
    fn new(session: &'a Session) -> Paths<'a> {
        Paths {
            session,
            known: BTreeMap::new(),
        }
    }

    /// What a layer shows, as an agent names it. Nothing when its sample or
    /// population is gone.
    fn of(&mut self, layer: &Layer) -> Option<String> {
        let Some(population) = layer.population else {
            return Some(ALL_EVENTS.to_owned());
        };
        let session = self.session;
        self.known
            .entry(layer.sample)
            .or_insert_with(|| {
                paths(session, layer.sample)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(id, path)| (id, path.join("/")))
                    .collect()
            })
            .get(&population)
            .cloned()
    }
}

/// The plots of a page for the reply of `show_layout`: their ids, which
/// `change_layout` takes, and what each shows.
pub(super) fn plots(session: &Session, layout: &LayoutRecord) -> Value {
    let mut known = Paths::new(session);
    let mut rows = Vec::new();
    let mut total = 0;
    for (id, plot) in plots_of(layout) {
        total += 1;
        // What does not fit in the reply is not looked up.
        if rows.len() >= MAX_PLOTS {
            continue;
        }
        let shown: BTreeSet<String> = plot
            .layers
            .iter()
            .take(MAX_OVERLAY)
            .map(|layer| known.of(layer).unwrap_or_else(|| "(gone)".to_owned()))
            .collect();
        let samples: Vec<u64> = plot
            .layers
            .iter()
            .take(MAX_OVERLAY)
            .map(|layer| layer.sample)
            .collect();
        let controls: Vec<u64> = plot
            .layers
            .iter()
            .filter(|layer| layer.control)
            .map(|layer| layer.sample)
            .collect();
        let mut row = json!({
            "plot": id,
            "x": plot.x_param,
            "samples": samples,
            "population": shown,
        });
        if let Some(y) = &plot.y_param {
            row["y"] = json!(y);
        }
        if plot.layers.len() > MAX_OVERLAY {
            row["more_samples"] = json!(plot.layers.len() - MAX_OVERLAY);
        }
        if !controls.is_empty() {
            row["controls"] = json!(controls);
        }
        rows.push(row);
    }
    json!({ "count": total, "list": shortened(rows, 10_000) })
}

fn plots_of(layout: &LayoutRecord) -> impl Iterator<Item = (u64, &PlotItem)> {
    layout.items.iter().filter_map(|item| match &item.kind {
        ItemKind::Plot(plot) => Some((item.id, plot)),
        ItemKind::Text(_) => None,
    })
}

/// Changes every plot whose id is in `chosen`.
fn each_plot(layout: &mut LayoutRecord, chosen: &BTreeSet<u64>, mut change: impl FnMut(&mut PlotItem)) {
    for item in &mut layout.items {
        if let ItemKind::Plot(plot) = &mut item.kind
            && chosen.contains(&item.id)
        {
            change(plot);
        }
    }
}

/// A list of ids, or nothing when the argument is left out.
fn id_list(arguments: &Map<String, Value>, key: &str) -> Result<Option<Vec<u64>>, AppError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_array()
            .and_then(|items| items.iter().map(Value::as_u64).collect())
            .map(Some)
            .ok_or_else(|| AppError::invalid(format!("{key} must be a list of ids."))),
    }
}

/// The plots an argument names, which must be on the page.
fn plot_list(
    arguments: &Map<String, Value>,
    key: &str,
    layout: &LayoutRecord,
) -> Result<Option<BTreeSet<u64>>, AppError> {
    let Some(ids) = id_list(arguments, key)? else {
        return Ok(None);
    };
    match ids
        .iter()
        .find(|id| !plots_of(layout).any(|(plot, _)| plot == **id))
    {
        Some(id) => Err(AppError::not_found(format!(
            "The layout has no plot {id}. show_layout gives the numbers of its plots."
        ))),
        None => Ok(Some(ids.into_iter().collect())),
    }
}

/// The samples of the workspace by id.
type Rows = BTreeMap<u64, SampleRow>;

fn rows_of(ids: &[u64], rows: &Rows) -> Result<Vec<SampleRow>, AppError> {
    ids.iter()
        .map(|id| {
            rows.get(id)
                .cloned()
                .ok_or_else(|| AppError::not_found(format!("The workspace has no sample {id}.")))
        })
        .collect()
}

/// The words `make_layout` puts above a plot.
fn name_above(plot: &PlotItem, rows: &Rows) -> Option<String> {
    let row = rows.get(&plot.layers.first()?.sample)?;
    Some(title(&row.name, row.well.as_deref(), plot.width))
}

/// The page as plots with their titles, for setting it out. A plot without
/// a title gets one. The error says what cannot be set out.
fn parts(layout: &LayoutRecord, titled: &BTreeMap<u64, u64>, rows: &Rows) -> Result<Vec<Part>, AppError> {
    let used: BTreeSet<u64> = titled.values().copied().collect();
    let texts: BTreeMap<u64, _> = layout
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Text(text) => Some((item.id, text)),
            ItemKind::Plot(_) => None,
        })
        .collect();
    if texts.keys().any(|id| !used.contains(id)) {
        return Err(AppError::invalid(
            "The page has texts that are not the title of a plot, so FlowGo cannot set it out again without covering them. Make a new layout with make_layout, or let the person arrange this one under Layouts.",
        ));
    }
    let mut next = layout.next_item_id();
    let mut parts = Vec::new();
    for (id, plot) in plots_of(layout) {
        let [layer] = plot.layers.as_slice() else {
            return Err(AppError::invalid(
                "The page has a plot that shows more than one sample or none. Only plots of one sample can be set out as a grid or a plate.",
            ));
        };
        let row = rows
            .get(&layer.sample)
            .ok_or_else(|| {
                AppError::invalid(format!(
                    "Plot {id} is of a sample that is no longer in the workspace. Take it off first, with remove_plots."
                ))
            })?
            .clone();
        let (title, named) = match titled
            .get(&id)
            .and_then(|title| Some((*title, *texts.get(title)?)))
        {
            Some((title, text)) => (
                (title, text.clone()),
                name_above(plot, rows).as_ref() == Some(&text.text),
            ),
            None => {
                next += 1;
                ((next - 1, new_title()), true)
            }
        };
        parts.push(Part {
            title,
            named,
            id,
            plot: plot.clone(),
            row,
        });
    }
    Ok(parts)
}

/// How a page stands that FlowGo set out: at the wells' places, or as a
/// grid of so many columns.
#[derive(Clone, Copy, PartialEq)]
enum Standing {
    Plate,
    Grid(u32),
}

impl Standing {
    fn places(self, parts: &[Part]) -> Result<Vec<(u32, u32)>, AppError> {
        let rows: Vec<&SampleRow> = parts.iter().map(|part| &part.row).collect();
        places(
            &rows,
            match self {
                Standing::Plate => None,
                Standing::Grid(columns) => Some(columns),
            },
        )
    }
}

/// How the page stands, or nothing when a person arranged it: it is set out
/// again in each way and compared.
fn standing(layout: &LayoutRecord, titled: &BTreeMap<u64, u64>, rows: &Rows) -> Option<Standing> {
    if titled.is_empty() || titled.len() != plots_of(layout).count() {
        return None;
    }
    let across: BTreeSet<u64> = plots_of(layout).map(|(_, plot)| plot.x.to_bits()).collect();
    let boxes = |items: &[Item]| -> Vec<[f64; 4]> {
        items
            .iter()
            .map(|item| match &item.kind {
                ItemKind::Plot(plot) => [plot.x, plot.y, plot.width, plot.height],
                ItemKind::Text(text) => [text.x, text.y, 0.0, 0.0],
            })
            .collect()
    };
    let now = boxes(&layout.items);
    [Standing::Plate, Standing::Grid(across.len() as u32)]
        .into_iter()
        .find(|way| {
            let Ok(parts) = parts(layout, titled, rows) else {
                return false;
            };
            let Ok(places) = way.places(&parts) else {
                return false;
            };
            let (_, items) = set_out(parts, &places);
            let then = boxes(&items);
            now.len() == then.len()
                && now
                    .iter()
                    .flatten()
                    .zip(then.iter().flatten())
                    .all(|(a, b)| (a - b).abs() < 0.5)
        })
}

/// Takes off the plots that `gone` holds or that have no layer left, with
/// their titles. Gives whether any went.
fn take_off(layout: &mut LayoutRecord, titled: &mut BTreeMap<u64, u64>, gone: &BTreeSet<u64>) -> bool {
    let off: BTreeSet<u64> = plots_of(layout)
        .filter(|(id, plot)| gone.contains(id) || plot.layers.is_empty())
        .map(|(id, _)| id)
        .collect();
    let mut items = off.clone();
    for id in &off {
        items.extend(titled.remove(id));
    }
    layout.items.retain(|item| !items.contains(&item.id));
    !off.is_empty()
}

/// Adds samples to plots as further layers, each in a colour the plot does
/// not have yet. `with` holds the population each layer shows.
fn add_layers(plot: &mut PlotItem, with: &[(SampleRow, Option<u64>)]) -> Result<(), AppError> {
    if plot.y_param.is_some() {
        return Err(AppError::invalid(
            "Only histograms are laid over each other, and this plot has a y parameter. Set y: none, or make a layout of one plot per sample.",
        ));
    }
    for (row, population) in with {
        if plot
            .layers
            .iter()
            .any(|layer| layer.sample == row.id && layer.population == *population)
        {
            continue;
        }
        if plot.layers.len() >= MAX_OVERLAY {
            return Err(AppError::invalid(format!(
                "A plot holds at most {MAX_OVERLAY} samples laid over each other."
            )));
        }
        let color = PALETTE
            .iter()
            .find(|color| {
                plot.layers
                    .iter()
                    .all(|layer| !layer.color.eq_ignore_ascii_case(color))
            })
            .unwrap_or(&PALETTE[plot.layers.len() % PALETTE.len()]);
        plot.layers.push(Layer {
            sample: row.id,
            population: *population,
            color: (*color).to_owned(),
            label: None,
            control: false,
        });
    }
    plot.legend = true;
    Ok(())
}

/// The population the first layer shows, for the samples that join it.
fn population_of(plot: &PlotItem, known: &mut Paths<'_>) -> Result<Option<String>, AppError> {
    match plot.layers.first() {
        Some(layer) if layer.population.is_some() => known.of(layer).map(Some).ok_or_else(|| {
            AppError::invalid(
                "The population a plot shows is no longer in its sample's gates. Give population as well.",
            )
        }),
        _ => Ok(None),
    }
}

/// `change_layout`.
pub fn change(session: &Session, arguments: &Map<String, Value>) -> Result<Value, AppError> {
    let id = layout_id(arguments)?;
    let before = record(session, id)?;
    let mut layout = before.clone();
    let rows: Rows = session.samples()?.into_iter().map(|row| (row.id, row)).collect();
    let mut known = Paths::new(session);
    let mut titled = titles(&layout.items, |plot| name_above(plot, &rows));
    let stood = standing(&layout, &titled, &rows);
    let mut moved = false;
    let mut without = Vec::new();

    if let Some(name) = text_of(arguments, "name") {
        layout.name = name.to_owned();
    }
    let named = plot_list(arguments, "plots", &layout)?;
    if let Some(gone) = plot_list(arguments, "remove_plots", &layout)? {
        moved |= take_off(&mut layout, &mut titled, &gone);
    }
    let chosen = |layout: &LayoutRecord| -> BTreeSet<u64> {
        plots_of(layout)
            .map(|(id, _)| id)
            .filter(|id| named.as_ref().is_none_or(|named| named.contains(id)))
            .collect()
    };
    if let Some(gone) = id_list(arguments, "remove_samples")? {
        let on = chosen(&layout);
        if let Some(id) = gone.iter().find(|id| {
            !plots_of(&layout).any(|(plot, item)| {
                on.contains(&plot) && item.layers.iter().any(|layer| layer.sample == **id)
            })
        }) {
            return Err(AppError::not_found(format!(
                "No plot of the layout shows the sample {id}."
            )));
        }
        each_plot(&mut layout, &on, |plot| {
            plot.layers.retain(|layer| !gone.contains(&layer.sample));
        });
        moved |= take_off(&mut layout, &mut titled, &BTreeSet::new());
    }
    let mut on = chosen(&layout);
    if on.is_empty() {
        return Err(AppError::invalid(
            "No plot would be left to change. A layout nobody needs is removed under Layouts.",
        ));
    }

    // What the plots show.
    let shown: BTreeSet<u64> = plots_of(&layout)
        .filter(|(id, _)| on.contains(id))
        .flat_map(|(_, plot)| plot.layers.iter().map(|layer| layer.sample))
        .collect();
    let shown: Vec<SampleRow> = shown.iter().filter_map(|id| rows.get(id).cloned()).collect();
    let axis = |key: &str| -> Result<Option<String>, AppError> {
        match text_of(arguments, key) {
            Some(_) if shown.is_empty() => Err(AppError::invalid(
                "None of the plots' samples is in the workspace any more.",
            )),
            Some(asked) => parameter(session, &shown, asked).map(Some),
            None => Ok(None),
        }
    };
    if let Some(x) = axis("x")? {
        each_plot(&mut layout, &on, |plot| plot.x_param.clone_from(&x));
    }
    if text_of(arguments, "y").is_some_and(|y| y.eq_ignore_ascii_case(NONE)) {
        each_plot(&mut layout, &on, |plot| plot.y_param = None);
    } else if let Some(y) = axis("y")? {
        if plots_of(&layout)
            .any(|(id, plot)| on.contains(&id) && plot.y_param.is_none() && plot.layers.len() > 1)
        {
            return Err(AppError::invalid(
                "Samples laid over each other are histograms, which have no y parameter. Make a grid with make_layout.",
            ));
        }
        each_plot(&mut layout, &on, |plot| plot.y_param = Some(y.clone()));
    }
    if let Some(axis) = text_of(arguments, "count_axis") {
        let mode = match axis {
            "count" => YMode::Count,
            "percent_of_max" => YMode::Modal,
            _ => return Err(AppError::invalid("count_axis is percent_of_max or count.")),
        };
        each_plot(&mut layout, &on, |plot| plot.y_mode = mode);
    }
    if let Some(gates) = arguments.get("gates").and_then(Value::as_bool) {
        each_plot(&mut layout, &on, |plot| plot.gates = gates);
    }
    if let Some(asked) = text_of(arguments, "population") {
        let asked = Some(asked).filter(|asked| !asked.eq_ignore_ascii_case(ALL_EVENTS));
        let (with, lack) = with_population(session, shown, asked)?;
        without.extend(lack);
        let with: BTreeMap<u64, Option<u64>> = with.into_iter().map(|(row, id)| (row.id, id)).collect();
        each_plot(&mut layout, &on, |plot| {
            let mut seen = BTreeSet::new();
            plot.layers
                .retain_mut(|layer| match with.get(&layer.sample).copied() {
                    Some(population) => {
                        layer.population = population;
                        // Two populations of a sample are now the same one.
                        seen.insert(layer.sample)
                    }
                    None => false,
                });
        });
        moved |= take_off(&mut layout, &mut titled, &BTreeSet::new());
        on = chosen(&layout);
    }

    let mut way = match text_of(arguments, "arrange") {
        Some("plate") => Some(Standing::Plate),
        Some("grid") => None,
        None => stood,
        Some(_) => return Err(AppError::invalid("arrange is grid or plate.")),
    };
    let columns = columns_of(arguments);
    let asked = columns.is_some() || text_of(arguments, "arrange").is_some();

    // Samples that join.
    if let Some(ids) = id_list(arguments, "add_samples")? {
        let new = rows_of(&ids, &rows)?;
        let pages: Vec<&PlotItem> = plots_of(&layout).map(|(_, plot)| plot).collect();
        let over = named.is_some()
            || pages.iter().any(|plot| plot.layers.len() > 1)
            || (pages.len() == 1 && pages[0].y_param.is_none() && titled.is_empty() && !asked);
        if over {
            for item in &mut layout.items {
                if let ItemKind::Plot(plot) = &mut item.kind
                    && on.contains(&item.id)
                {
                    let population = population_of(plot, &mut known)?;
                    let (with, lack) = with_population(session, new.clone(), population.as_deref())?;
                    for row in lack {
                        if !without.contains(&row) {
                            without.push(row);
                        }
                    }
                    add_layers(plot, &with)?;
                }
            }
        } else {
            if way.is_none() && !asked {
                return Err(AppError::invalid(
                    "A person arranged this page, so FlowGo does not know where new plots go. Say arrange: grid or plate to set the whole page out again, or name the plots to lay the samples over.",
                ));
            }
            let mut like = pages[0].clone();
            let population = population_of(&like, &mut known)?;
            let kind = |plot: &PlotItem| (plot.x_param.clone(), plot.y_param.clone());
            for plot in &pages {
                if kind(plot) != kind(&like) || population_of(plot, &mut known)? != population {
                    return Err(AppError::invalid(
                        "The page's plots show different parameters or populations, so FlowGo does not know which the new samples get. Name the plots to lay the samples over, or make a new layout.",
                    ));
                }
            }
            let there: BTreeSet<u64> = pages
                .iter()
                .flat_map(|plot| plot.layers.iter().map(|layer| layer.sample))
                .collect();
            let (with, lack) = with_population(session, new, population.as_deref())?;
            without.extend(lack);
            for (row, population) in with {
                if there.contains(&row.id) {
                    continue;
                }
                like.layers.truncate(1);
                like.layers[0].sample = row.id;
                like.layers[0].population = population;
                like.layers[0].label = None;
                like.layers[0].control = false;
                let id = layout.next_item_id();
                layout.items.push(Item {
                    id,
                    kind: ItemKind::Plot(like.clone()),
                });
                moved = true;
            }
            let count = plots_of(&layout).count();
            if count > MAX_PLOTS {
                return Err(AppError::invalid(format!(
                    "{count} plots are too many for a page: {MAX_PLOTS} at most. Make several layouts."
                )));
            }
        }
    }

    if let Some(controls) = id_list(arguments, "controls")? {
        if let Some(id) = controls.iter().find(|id| {
            !plots_of(&layout).any(|(_, plot)| plot.layers.iter().any(|layer| layer.sample == **id))
        }) {
            return Err(AppError::not_found(format!(
                "No plot of the layout shows the sample {id}, so it cannot stay on every page. Add it with add_samples."
            )));
        }
        let all = plots_of(&layout).map(|(id, _)| id).collect();
        each_plot(&mut layout, &all, |plot| {
            for layer in &mut plot.layers {
                layer.control = controls.contains(&layer.sample);
            }
        });
    }

    if asked || (moved && stood.is_some()) {
        let parts = parts(&layout, &titled, &rows)?;
        let usual = usual_columns(parts.len());
        way = match (way, columns) {
            (Some(Standing::Plate), _) if text_of(arguments, "arrange").is_some() => way,
            (_, Some(columns)) => Some(Standing::Grid(columns)),
            (None, None) => Some(Standing::Grid(usual)),
            // A single row was a page with few plots, not a wish for one row.
            (Some(Standing::Grid(columns)), None) if plots_of(&before).count() <= columns as usize => {
                Some(Standing::Grid(usual))
            }
            (way, None) => way,
        };
        let places = way.unwrap_or(Standing::Grid(usual)).places(&parts)?;
        (layout.page, layout.items) = set_out(parts, &places);
    }

    let changed = layout != before;
    let report = session.update_layout(UpdateLayout {
        id,
        layout: layout.clone(),
        label: None,
    })?;
    let name = report
        .layouts
        .iter()
        .find(|row| row.id == id)
        .map(|row| row.layout.name.clone());
    Ok(json!({
        "layout": id,
        "name": name,
        "changed": changed,
        "plots": plots_of(&layout).count(),
        "page_points": [layout.page.width.round(), layout.page.height.round()],
        "without_the_population": { "count": without.len(), "samples": shortened(without, 3_000) },
        "note": if changed {
            "Look at it with show_layout. One undo takes the change back."
        } else {
            "The layout was like this already, so nothing was changed."
        },
    }))
}

fn layout_id(arguments: &Map<String, Value>) -> Result<u64, AppError> {
    arguments
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| AppError::invalid("id must be a layout's id from list_layouts."))
}

fn record(session: &Session, id: u64) -> Result<LayoutRecord, AppError> {
    session
        .layouts()?
        .into_iter()
        .find(|row| row.id == id)
        .map(|row| row.layout)
        .ok_or_else(|| AppError::not_found(format!("The workspace has no layout {id}.")))
}

/// Whether a page shows the same thing twice: two plots alike, or two layers
/// of a plot.
fn repeats_itself(page: &LayoutRecord) -> bool {
    let mut plots = BTreeSet::new();
    plots_of(page).any(|(_, plot)| {
        let mut layers = BTreeSet::new();
        let twice = plot
            .layers
            .iter()
            .any(|layer| !layers.insert((layer.sample, layer.population)));
        twice || (!layers.is_empty() && !plots.insert((&plot.x_param, &plot.y_param, layers)))
    })
}

/// `repeat_layout`.
pub fn repeat(session: &Session, mut arguments: Map<String, Value>, yes: bool) -> Result<Value, AppError> {
    let id = layout_id(&arguments)?;
    let layout = record(session, id)?;
    let rows = picked(session, &mut arguments)?;
    let arrange = match text_of(&arguments, "arrange") {
        None | Some("pages") => Repeat::Pages,
        Some("grid") => Repeat::Grid,
        Some(_) => return Err(AppError::invalid("arrange is pages or grid.")),
    };
    let path = std::path::PathBuf::from(
        text_of(&arguments, "path").ok_or_else(|| AppError::invalid("path is the file to write."))?,
    );
    let dpi = arguments.get("dpi").and_then(Value::as_f64);

    // A page of several samples becomes the same sample over and over, which
    // is not what anybody means. The first sample with everything the page
    // shows tells; a control's own page shows it twice by nature.
    let controls: BTreeSet<u64> = plots_of(&layout)
        .flat_map(|(_, plot)| plot.layers.iter())
        .filter(|layer| layer.control)
        .map(|layer| layer.sample)
        .collect();
    let templates = session.templates(&layout);
    for row in rows.iter().filter(|row| !controls.contains(&row.id)) {
        let (page, missing) = Session::iterated(&layout, &session.sampled(row.id)?, &templates);
        if missing.is_empty() {
            if repeats_itself(&page) && !repeats_itself(&layout) {
                return Err(AppError::invalid(
                    "The layout shows several samples in the same way. Repeated, each of them is replaced by the sample of the page, so every page would show that one several times. Name the samples that stay on every page with change_layout, controls, or make a layout of one sample and repeat that.",
                ));
            }
            break;
        }
    }

    let there = session.batch_replaces(&path, arrange, &rows)?;
    if !yes && let Some(first) = there.first() {
        return Err(AppError::new(
            HELD,
            match there.len() {
                1 => format!("{} exists and would be replaced.", first.display()),
                more => format!(
                    "{more} files exist and would be replaced, such as {}.",
                    first.display()
                ),
            },
        ));
    }
    let columns = columns_of(&arguments).or_else(|| {
        // No wider than an image can be: a tile is at most the whole page.
        let widest = f64::from(flowgo_layout::render::MAX_PIXELS) * 72.0 / checked_dpi(dpi).ok()?;
        let fit = (widest / layout.page.width).floor().max(1.0) as u32;
        Some(usual_columns(rows.len()).min(fit))
    });
    let report = session.batch_layout(&BatchArgs {
        id,
        group: None,
        samples: Some(rows.iter().map(|row| row.id).collect()),
        path,
        dpi,
        arrange,
        columns,
    })?;
    let pages: usize = report.files.iter().map(|file| file.pages).sum();
    let files: Vec<Value> = report.files.iter().map(|file| json!(file.path)).collect();
    let warnings: Vec<Value> = report.warnings.iter().map(|warning| json!(warning)).collect();
    Ok(json!({
        "layout": id,
        "samples": report.samples,
        "pages": pages,
        "files": { "count": files.len(), "list": shortened(files, 4_000) },
        "warnings": { "count": warnings.len(), "list": shortened(warnings, 4_000) },
        "note": "The layout itself is unchanged.",
    }))
}
