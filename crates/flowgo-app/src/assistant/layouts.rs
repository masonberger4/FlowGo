//! The tools that make a layout, show it, and give a plate's heat map.
//!
//! An agent says what to draw, by the names a person uses. FlowGo sets the
//! sizes, the places and the colours, so that no model works out points on
//! a page.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use flowgo_layout::{Item, ItemKind, Layer, PALETTE, Page, PlotItem, TextItem, YMode};
use serde_json::{Map, Value, json};

use super::plates::{shortened, text_of};
use super::steps::{paths, picked};
use crate::layout::{CreateLayout, RenderArgs};
use crate::overlays::OverlayArgs;
use crate::page_titles::{self, ABOVE, RIGHT, TITLE};
use crate::plate::{HeatmapArgs, HeatmapStat, well_of_name, well_position};
use crate::plate_picture::PlateExportArgs;
use crate::{AppError, SampleRow, Session};

/// The statistics a heat map shows.
pub(super) const HEAT_STATS: [&str; 15] = [
    "count",
    "freq_parent",
    "freq_grandparent",
    "freq_total",
    "mean",
    "geometric_mean",
    "median",
    "percentile",
    "mode",
    "sd",
    "cv",
    "robust_sd",
    "robust_cv",
    "mad",
    "mad_percent",
];

/// The most curves of an overlay: more cannot be told apart by colour.
pub(super) const MAX_OVERLAY: usize = PALETTE.len();
/// The most plots of a page.
pub(crate) const MAX_PLOTS: usize = 96;
/// The room at the edges of the page, in points.
pub(crate) const MARGIN: f64 = 24.0;
/// The room left of a plot for its y axis.
const LEFT: f64 = 58.0;
/// The room below a plot for its x axis.
const BELOW: f64 = 42.0;
/// The longest side of the picture an agent gets, in pixels.
const PICTURE: f64 = 1_600.0;

/// How the plots stand on the page.
#[derive(Clone, Copy, PartialEq)]
enum Arrange {
    Overlay,
    Grid,
    Plate,
}

/// A path of names as an agent writes it, which may have spaces around the
/// slashes. Names can hold slashes themselves, so the whole is compared.
pub(super) fn same_path(path: &[String], asked: &str) -> bool {
    path.join("/") == asked || path.join(" / ") == asked
}

/// The parameter an agent named, by its short name or its label. A label
/// that both a detector and its unmixed result carry means the result.
pub(super) fn parameter(session: &Session, rows: &[SampleRow], asked: &str) -> Result<String, AppError> {
    for row in rows {
        let known = session.parameter_rows(row.id)?;
        let labelled = |wanted: bool| {
            known.iter().find(|parameter| {
                parameter.calculated == wanted
                    && parameter
                        .label
                        .as_deref()
                        .is_some_and(|label| label.trim().eq_ignore_ascii_case(asked))
            })
        };
        if let Some(found) = known
            .iter()
            .find(|parameter| parameter.name == asked)
            .or_else(|| labelled(true))
            .or_else(|| labelled(false))
            .or_else(|| {
                known
                    .iter()
                    .find(|parameter| parameter.name.eq_ignore_ascii_case(asked))
            })
        {
            return Ok(found.name.clone());
        }
    }
    // Instruments name the side scatter in many ways, so the parameters that
    // begin alike are named.
    let start: String = asked.to_lowercase().chars().take(3).collect();
    let alike: Vec<String> = session
        .parameter_rows(rows[0].id)?
        .into_iter()
        .filter(|parameter| {
            parameter.name.to_lowercase().contains(&start)
                || parameter
                    .label
                    .as_ref()
                    .is_some_and(|label| label.to_lowercase().contains(&start))
        })
        .map(|parameter| parameter.name)
        .take(12)
        .collect();
    Err(AppError::not_found(format!(
        "None of these samples has a parameter named or labelled {asked}. {}",
        if alike.is_empty() {
            "sample_parameters lists them.".to_owned()
        } else {
            format!(
                "There are {}. sample_parameters lists them all.",
                alike.join(", ")
            )
        }
    )))
}

/// The samples that have a population, with its id in each, and those that
/// lack it, for the reply.
pub(super) type Found = (Vec<(SampleRow, Option<u64>)>, Vec<Value>);

/// Finds the population `asked` in every sample. Without one, every sample
/// shows all events.
pub(super) fn with_population(
    session: &Session,
    rows: Vec<SampleRow>,
    asked: Option<&str>,
) -> Result<Found, AppError> {
    let Some(asked) = asked else {
        return Ok((rows.into_iter().map(|row| (row, None)).collect(), Vec::new()));
    };
    let (mut with, mut without) = (Vec::new(), Vec::new());
    for row in rows {
        match paths(session, row.id)?
            .into_iter()
            .find(|(_, path)| same_path(path, asked))
        {
            Some((id, _)) => with.push((row, Some(id))),
            None => without.push(json!({ "sample": row.id, "name": row.name })),
        }
    }
    if with.is_empty() {
        return Err(AppError::not_found(format!(
            "None of these samples has a population {asked}. plate_gates shows their populations: give the whole path, such as Cells/Single Cells."
        )));
    }
    Ok((with, without))
}

/// Where a sample's well is on its plate: from the file's own keyword, or
/// else from the start of the file name, as on the heat map screen.
fn place(row: &SampleRow) -> Option<(u32, u32)> {
    row.well
        .as_deref()
        .and_then(well_position)
        .or_else(|| well_of_name(&row.name).and_then(well_position))
}

/// The row and column of each plot on the page, counted from 0.
pub(super) fn places(rows: &[&SampleRow], columns: Option<u32>) -> Result<Vec<(u32, u32)>, AppError> {
    if let Some(columns) = columns {
        return Ok((0..rows.len() as u32)
            .map(|at| (at / columns, at % columns))
            .collect());
    }
    let mut taken: BTreeMap<(u32, u32), &str> = BTreeMap::new();
    let mut places = Vec::with_capacity(rows.len());
    for row in rows {
        let at = place(row).ok_or_else(|| {
            AppError::invalid(format!(
                "{} names no well, so it has no place on a plate. Use arrange: grid.",
                row.name
            ))
        })?;
        if let Some(other) = taken.insert(at, &row.name) {
            return Err(AppError::invalid(format!(
                "{other} and {} have the same well. Pick the samples of one plate, or use arrange: grid.",
                row.name
            )));
        }
        places.push(at);
    }
    // The empty rows and columns before the first well take no room.
    let top = places.iter().map(|at| at.0).min().unwrap_or(0);
    let left = places.iter().map(|at| at.1).min().unwrap_or(0);
    Ok(places.iter().map(|at| (at.0 - top, at.1 - left)).collect())
}

/// The plots in a row, and the side of a plot, for a page that is easy to
/// read: a few large ones on a Letter page, or many on a wider one.
pub(crate) fn usual_columns(plots: usize) -> u32 {
    match plots {
        0 | 1 => 1,
        2..=4 => 2,
        5..=9 => 3,
        10..=30 => 5,
        _ => 12,
    }
}

pub(crate) fn side(columns: u32) -> f64 {
    match columns {
        1 => 360.0,
        2 => 200.0,
        _ => 116.0,
    }
}

/// A plot of one sample with its title, as `make_layout` puts it on a page.
pub(crate) struct Part {
    pub(crate) title: (u64, TextItem),
    /// Whether the title is the sample's name, written again when the
    /// plot's width changes. Words of the person's own stay.
    pub(crate) named: bool,
    pub(crate) id: u64,
    pub(crate) plot: PlotItem,
    pub(crate) row: SampleRow,
}

/// A page of plots, one at each place (row and column from 0), all of the
/// size that suits so many across.
pub(crate) fn set_out(parts: Vec<Part>, places: &[(u32, u32)]) -> (Page, Vec<Item>) {
    let across = 1 + places.iter().map(|at| at.1).max().unwrap_or(0);
    let down = 1 + places.iter().map(|at| at.0).max().unwrap_or(0);
    let side = side(across);
    let (wide, tall) = (LEFT + side + RIGHT, ABOVE + side + BELOW);
    let mut page = Page::default();
    page.width = page.width.max(2.0 * MARGIN + f64::from(across) * wide);
    page.height = page.height.max(2.0 * MARGIN + f64::from(down) * tall);
    let mut items = Vec::with_capacity(2 * parts.len());
    for (part, (down, across)) in parts.into_iter().zip(places) {
        let mut plot = part.plot;
        plot.x = MARGIN + f64::from(*across) * wide + LEFT;
        plot.y = MARGIN + f64::from(*down) * tall + ABOVE;
        plot.width = side;
        plot.height = side;
        plot.legend = false;
        let (id, mut text) = part.title;
        (text.x, text.y) = page_titles::place(&plot);
        if part.named {
            text.text = page_titles::title(&part.row.name, part.row.well.as_deref(), side);
        }
        items.push(Item {
            id,
            kind: ItemKind::Text(text),
        });
        items.push(Item {
            id: part.id,
            kind: ItemKind::Plot(plot),
        });
    }
    (page, items)
}

/// A title still without its place and words, which `set_out` gives it.
pub(crate) fn new_title() -> TextItem {
    TextItem {
        x: 0.0,
        y: 0.0,
        text: String::new(),
        size: TITLE,
        width: None,
        height: None,
        color: None,
        border: None,
    }
}

/// The plots in a row that an agent asked for.
pub(super) fn columns_of(arguments: &Map<String, Value>) -> Option<u32> {
    arguments
        .get("columns")
        .and_then(Value::as_u64)
        .map(|columns| columns.clamp(1, 24) as u32)
}

/// `make_layout`.
pub fn make(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let rows = picked(session, &mut arguments)?;
    let x = text_of(&arguments, "x")
        .ok_or_else(|| AppError::invalid("Say which parameter is on the x axis: its name or label."))?;
    let x_param = parameter(session, &rows, x)?;
    let y_param = text_of(&arguments, "y")
        .map(|y| parameter(session, &rows, y))
        .transpose()?;
    let population = text_of(&arguments, "population");
    let (rows, without) = with_population(session, rows, population)?;
    let arrange = match text_of(&arguments, "arrange") {
        Some("overlay") => Arrange::Overlay,
        Some("grid") => Arrange::Grid,
        Some("plate") => Arrange::Plate,
        None if y_param.is_none() && rows.len() <= MAX_OVERLAY => Arrange::Overlay,
        None => Arrange::Grid,
        Some(_) => return Err(AppError::invalid("arrange is overlay, grid or plate.")),
    };
    let y_mode = match text_of(&arguments, "count_axis") {
        Some("count") => YMode::Count,
        None | Some("percent_of_max") => YMode::Modal,
        Some(_) => return Err(AppError::invalid("count_axis is percent_of_max or count.")),
    };
    let gates = arguments.get("gates").and_then(Value::as_bool).unwrap_or(true);
    if arrange == Arrange::Overlay && y_param.is_some() {
        return Err(AppError::invalid(
            "An overlay is of histograms: leave y out, or use arrange: grid.",
        ));
    }
    let most = if arrange == Arrange::Overlay {
        MAX_OVERLAY
    } else {
        MAX_PLOTS
    };
    if rows.len() > most {
        return Err(AppError::invalid(format!(
            "{} samples are too many: {most} at most. {}",
            rows.len(),
            if arrange == Arrange::Overlay {
                "Pick fewer, or use arrange: grid or plate."
            } else {
                "Pick one plate, or make several layouts."
            }
        )));
    }

    let layer = |(row, population): &(SampleRow, Option<u64>), at: usize| Layer {
        sample: row.id,
        population: *population,
        color: PALETTE[at % PALETTE.len()].to_owned(),
        label: None,
        control: false,
    };
    let plot = |x: f64, y: f64, side: f64, layers: Vec<Layer>| PlotItem {
        x,
        y,
        width: side,
        height: side,
        x_param: x_param.clone(),
        y_param: y_param.clone(),
        y_mode,
        legend: arrange == Arrange::Overlay,
        gates,
        layers,
    };
    let (page, items) = if arrange == Arrange::Overlay {
        let layers = rows.iter().enumerate().map(|(at, row)| layer(row, at)).collect();
        let kind = ItemKind::Plot(plot(MARGIN + LEFT, MARGIN + ABOVE, side(1), layers));
        (Page::default(), vec![Item { id: 1, kind }])
    } else {
        let columns = match arrange {
            Arrange::Plate => None,
            _ => Some(columns_of(&arguments).unwrap_or(usual_columns(rows.len()))),
        };
        let samples: Vec<&SampleRow> = rows.iter().map(|(row, _)| row).collect();
        let places = places(&samples, columns)?;
        let parts = rows
            .iter()
            .zip(0..)
            .map(|(row, at)| Part {
                title: (2 * at + 1, new_title()),
                named: true,
                id: 2 * at + 2,
                plot: plot(0.0, 0.0, 0.0, vec![layer(row, 0)]),
                row: row.0.clone(),
            })
            .collect();
        set_out(parts, &places)
    };
    let name = text_of(&arguments, "name").map(str::to_owned);
    let (wide, tall) = (page.width, page.height);
    let report = session.create_filled_layout(CreateLayout { name }, page, items)?;
    let made = report.ids.first().copied();
    Ok(json!({
        "layout": made,
        "name": report.layouts.iter().find(|row| Some(row.id) == made).map(|row| row.layout.name.clone()),
        "x": x_param,
        "y": y_param,
        "samples": rows.len(),
        "plots": if arrange == Arrange::Overlay { 1 } else { rows.len() },
        "page_points": [wide.round(), tall.round()],
        "without_the_population": { "count": without.len(), "samples": shortened(without, 3_000) },
        "note": "The person sees it under Layouts. Look at it with show_layout.",
    }))
}

/// The path of a population that some of these samples have.
pub(super) fn population_path(
    session: &Session,
    rows: &[SampleRow],
    asked: &str,
) -> Result<Vec<String>, AppError> {
    for row in rows {
        let mut known = paths(session, row.id)?.into_iter().map(|(_, path)| path);
        if let Some(path) = known.find(|path| same_path(path, asked)) {
            return Ok(path);
        }
    }
    Err(AppError::not_found(format!(
        "None of these samples has a population {asked}. plate_gates shows their populations: give the whole path, such as Cells/Single Cells."
    )))
}

/// `overlay_conditions`: the overlays of a plate, by what its wells hold.
pub fn overlay(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let rows = picked(session, &mut arguments)?;
    let x = text_of(&arguments, "x")
        .ok_or_else(|| AppError::invalid("Say which parameter is on the x axis: its name or label."))?;
    let x_param = parameter(session, &rows, x)?;
    let path = match text_of(&arguments, "population") {
        None => Vec::new(),
        Some(asked) => population_path(session, &rows, asked)?,
    };
    let plots = match arguments.get("plots_by") {
        None | Some(Value::Null) => Vec::new(),
        // One column may come without the brackets.
        Some(Value::String(one)) => vec![one.clone()],
        Some(several) => serde_json::from_value(several.clone())?,
    };
    let report = session.overlay_layout(OverlayArgs {
        samples: rows.iter().map(|row| row.id).collect(),
        curves: text_of(&arguments, "curves_by").unwrap_or_default().to_owned(),
        plots,
        control: text_of(&arguments, "control").map(str::to_owned),
        path,
        x_param: x_param.clone(),
        y_mode: match text_of(&arguments, "count_axis") {
            Some("count") => YMode::Count,
            None | Some("percent_of_max") => YMode::Modal,
            Some(_) => return Err(AppError::invalid("count_axis is percent_of_max or count.")),
        },
        gates: arguments.get("gates").and_then(Value::as_bool).unwrap_or(true),
        name: text_of(&arguments, "name").map(str::to_owned),
    })?;
    let made = report.report.ids.first().copied();
    let row = report.report.layouts.iter().find(|row| Some(row.id) == made);
    Ok(json!({
        "layout": made,
        "name": row.map(|row| row.layout.name.clone()),
        "x": x_param,
        "plots": report.plots,
        "curves": report.curves,
        "samples": report.drawn,
        "page_points": row.map(|row| [row.layout.page.width.round(), row.layout.page.height.round()]),
        "notes": report.notes,
        "next": "The person sees it under Layouts. Look at it with show_layout.",
    }))
}

/// `list_layouts`: what is on each page, without its items: a plate's layout
/// has two hundred.
pub fn list(session: &Session) -> Result<Value, AppError> {
    let rows = session.layouts()?;
    let count = rows.len();
    let list = rows
        .iter()
        .map(|row| {
            let mut plots: BTreeMap<String, usize> = BTreeMap::new();
            for item in &row.layout.items {
                if let ItemKind::Plot(plot) = &item.kind {
                    let shown = match &plot.y_param {
                        Some(y) => format!("{} against {y}", plot.x_param),
                        None => plot.x_param.clone(),
                    };
                    *plots.entry(shown).or_default() += 1;
                }
            }
            json!({
                "id": row.id,
                "name": row.layout.name,
                "page_points": [row.layout.page.width.round(), row.layout.page.height.round()],
                "plots": plots.into_iter().take(12).collect::<BTreeMap<_, _>>(),
            })
        })
        .collect();
    Ok(json!({ "count": count, "layouts": shortened(list, 18_000) }))
}

/// `show_layout`: the page's picture and what could not be drawn.
pub fn show(session: &Session, arguments: &Map<String, Value>) -> Result<(Value, Vec<u8>), AppError> {
    let id = arguments
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| AppError::invalid("id must be a layout's id from list_layouts."))?;
    let row = session
        .layouts()?
        .into_iter()
        .find(|row| row.id == id)
        .ok_or_else(|| AppError::not_found(format!("The workspace has no layout {id}.")))?;
    let longest = row.layout.page.width.max(row.layout.page.height);
    let frame = session.render_layout(&RenderArgs {
        id,
        scale: Some((PICTURE / longest).clamp(0.25, 1.5)),
        sample: arguments.get("sample").and_then(Value::as_u64),
    })?;
    let warnings: Vec<Value> = frame.header["warnings"].as_array().cloned().unwrap_or_default();
    Ok((
        json!({
            "layout": id,
            "name": row.layout.name,
            "width": frame.header["width"],
            "height": frame.header["height"],
            "plots_with_gates": frame.header["plots_with_gates"],
            "warnings": { "count": warnings.len(), "list": shortened(warnings, 4_000) },
            "plots": super::change_layout::plots(session, &row.layout),
        }),
        frame.data,
    ))
}

/// A number short enough for a table: five significant digits.
fn short(value: f64) -> f64 {
    format!("{value:.4e}").parse().unwrap_or(value)
}

/// What the heat map an agent asks for shows, with its names looked up.
fn heat_args(session: &Session, arguments: &mut Map<String, Value>) -> Result<HeatmapArgs, AppError> {
    let rows = picked(session, arguments)?;
    let stat = text_of(arguments, "stat").unwrap_or_default();
    if !HEAT_STATS.contains(&stat) {
        return Err(AppError::invalid(format!(
            "stat is one of {}.",
            HEAT_STATS.join(", ")
        )));
    }
    let name = text_of(arguments, "parameter")
        .map(|asked| parameter(session, &rows, asked))
        .transpose()?;
    let mut path = Vec::new();
    if let Some(asked) = text_of(arguments, "population") {
        for row in &rows {
            if let Some((_, found)) = paths(session, row.id)?
                .into_iter()
                .find(|(_, path)| same_path(path, asked))
            {
                path = found;
                break;
            }
        }
        if path.is_empty() {
            return Err(AppError::not_found(format!(
                "None of these samples has a population {asked}. plate_gates shows their populations: give the whole path, such as Cells/Single Cells."
            )));
        }
    }
    Ok(HeatmapArgs {
        samples: rows.iter().map(|row| row.id).collect(),
        of: HeatmapStat {
            path,
            stat: stat.to_owned(),
            parameter: name,
            percentile: arguments.get("percentile").and_then(Value::as_f64),
        },
    })
}

/// `export_heat_map`: the same map as a picture file.
pub fn export_heat_map(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let plate = text_of(&arguments, "plate").map(str::to_owned);
    let map = heat_args(session, &mut arguments)?;
    let report = session.export_plate(&PlateExportArgs {
        map,
        file: text_of(&arguments, "path")
            .ok_or_else(|| AppError::invalid("path is the picture file to write."))?
            .into(),
        dpi: arguments.get("dpi").and_then(Value::as_f64),
        colors: text_of(&arguments, "colors").map(str::to_owned),
        reversed: arguments
            .get("reversed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        title: text_of(&arguments, "title").map(str::to_owned).or(plate),
    })?;
    Ok(json!(report))
}

/// `heat_map`: one number per well, laid out as the plate is.
pub fn heat_map(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let asked = heat_args(session, &mut arguments)?;
    let population = if asked.of.path.is_empty() {
        "All events".to_owned()
    } else {
        asked.of.path.join("/")
    };
    let reply = session.plate_heatmap(&asked)?;

    let mut wells: BTreeMap<(u32, u32), Option<f64>> = BTreeMap::new();
    let (mut nowhere, mut twice, mut problems) = (Vec::new(), Vec::new(), Vec::new());
    for cell in &reply.cells {
        if let Some(problem) = &cell.problem {
            problems.push(json!({ "sample": cell.sample, "name": cell.name, "problem": problem }));
        }
        let (Some(row), Some(column)) = (cell.row, cell.column) else {
            nowhere.push(json!({ "sample": cell.sample, "name": cell.name, "value": cell.value.map(short) }));
            continue;
        };
        match wells.entry((row, column)) {
            Entry::Vacant(free) => {
                free.insert(cell.value);
            }
            Entry::Occupied(_) => {
                twice.push(json!({ "sample": cell.sample, "name": cell.name, "well": cell.well }));
            }
        }
    }
    let down = wells.keys().map(|at| at.0 + 1).max().unwrap_or(0);
    let across = wells.keys().map(|at| at.1 + 1).max().unwrap_or(0);
    let table: Vec<Value> = (0..down)
        .map(|row| {
            let letter = char::from(b'A' + row as u8).to_string();
            std::iter::once(json!(letter))
                .chain(
                    (0..across).map(|column| json!(wells.get(&(row, column)).copied().flatten().map(short))),
                )
                .collect()
        })
        .collect();
    let at = |value: Option<f64>| {
        value.map(|value| {
            let cell = reply.cells.iter().find(|cell| cell.value == Some(value));
            json!({ "value": short(value), "well": cell.and_then(|cell| cell.well.clone()), "sample": cell.map(|cell| cell.sample) })
        })
    };
    let mut answer = json!({
        "population": population,
        "stat": asked.of.stat,
        "parameter": asked.of.parameter,
        "columns": std::iter::once(json!("row")).chain((1..=across).map(|column| json!(column))).collect::<Vec<_>>(),
        "rows": table,
        "lowest": at(reply.low),
        "highest": at(reply.high),
        "problems": { "count": problems.len(), "list": shortened(problems, 3_000) },
        "note": "The person can see it in color under Analyze, Heat map. export_heat_map writes it to a picture file.",
    });
    if !nowhere.is_empty() {
        answer["without_a_well"] = shortened(nowhere, 3_000);
    }
    if !twice.is_empty() {
        answer["left_out_same_well"] = json!({
            "why": "Another picked sample has this well already. Pick the samples of one plate.",
            "count": twice.len(),
            "list": shortened(twice, 3_000),
        });
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::{short, usual_columns};

    #[test]
    fn numbers_are_short() {
        assert_eq!(short(12_345.678), 12_346.0);
        assert_eq!(short(0.001_234_567), 0.001_234_6);
        assert_eq!(short(0.0), 0.0);
    }

    #[test]
    fn a_plate_gets_twelve_columns() {
        assert_eq!([1, 4, 9, 24, 96].map(usual_columns), [1, 2, 3, 5, 12]);
    }
}
