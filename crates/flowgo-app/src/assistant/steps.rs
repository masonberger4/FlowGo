//! The tools that each do one whole step of a plate: its gates, its results
//! table and the check of what was done.
//!
//! FlowGo makes the choices here by fixed rules (the axes of the gates, the
//! columns of the table, what counts as worth a look), so the same plate
//! gives the same answer whichever model calls the tool.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use super::plates::{ROOM, fitting, page, pick, picks, shortened};
use crate::auto::{AutoStepSpec, AutoTightness, ParameterRow, usual_steps};
use crate::auto_record::{LiveNotesArgs, brief};
use crate::comp::MatrixArgs;
use crate::conditions::{self, Conditions};
use crate::doubtful::{DoubtfulArgs, FEW_EVENTS, GateEffect, glow, labelled_detector};
use crate::off_scale_results::{RestingMedian, WORTH_SAYING, marked_text, order};
use crate::platemap::label_names;
use crate::positive::positive_name;
use crate::tables::{ColumnRecord, ColumnSpec, CreateTable, PreviewRow, TablePreview};
use crate::{AppError, SampleRow, Session};

/// The most columns `results_table` makes.
const MAX_COLUMNS: usize = 120;

/// The rows of a table page, unless the caller asks for fewer or more.
pub(super) const TABLE_PAGE: usize = 300;

/// The samples a step is for, which the caller must have named.
pub(super) fn picked(
    session: &Session,
    arguments: &mut Map<String, Value>,
) -> Result<Vec<SampleRow>, AppError> {
    if !picks(arguments) {
        return Err(AppError::invalid(
            "Say which samples: samples, plate, group or name_contains.",
        ));
    }
    let rows = pick(session, arguments)?;
    if rows.is_empty() {
        return Err(AppError::invalid(
            "No sample matches. list_samples shows the names and plates there are.",
        ));
    }
    Ok(rows)
}

/// `auto_gate_samples`, on samples picked by id, plate, group or name. With
/// no steps FlowGo places its usual ones on the parameters it finds by name.
pub fn auto_gate(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let rows = picked(session, &mut arguments)?;
    let tightness: AutoTightness = match arguments.remove("tightness") {
        Some(Value::Null) | None => AutoTightness::default(),
        Some(value) => serde_json::from_value(value)?,
    };
    let own = arguments
        .get("steps")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty);
    let mut placed = Value::Null;
    let mut notes = Vec::new();
    if own {
        let like = match arguments.get("like").and_then(Value::as_u64) {
            Some(like) => vec![like],
            None => rows.iter().map(|row| row.id).collect(),
        };
        let (like, parameters, steps) = usual(session, &like, tightness)?;
        placed = steps
            .iter()
            .map(|step| {
                json!({
                    "kind": step.kind,
                    "x": parameters[step.x].name,
                    "y": parameters[step.y].name,
                })
            })
            .collect();
        if !steps.iter().any(|step| step.kind == crate::auto::AutoKind::Live) {
            notes.push("No parameter is named or labelled as a viability dye, so no Live gate was placed. If the samples carry one, ask the person which detector it is in.");
        }
        arguments.insert("like".to_owned(), json!(like));
        arguments.insert("steps".to_owned(), json!(steps));
    } else if !arguments.contains_key("like") {
        return Err(AppError::invalid(
            "steps name parameters by their positions in one sample: say which with like. Or leave steps out and FlowGo picks them.",
        ));
    }
    let samples: Vec<u64> = rows.iter().map(|row| row.id).collect();
    arguments.insert("samples".to_owned(), json!(samples));
    if let Some(column) = arguments.remove("cell_line_column") {
        arguments.insert("cell_lines".to_owned(), column);
    }
    let report = session.auto_plate(serde_json::from_value(Value::Object(arguments))?)?;
    if report.off_scale.iter().any(|off| off.read_on.is_empty()) {
        notes.push("Some cells are too bright for the instrument, and no detector shows their viability dye alone. The Live gate leaves them out: tell the person, because they may be the brightest live cells.");
    } else if !report.off_scale.is_empty() {
        notes.push("Some cells are too bright for the instrument, and unmixing gets their viability dye wrong. The Live gate reads the dye of those cells on the detectors their stain hardly reaches. Their stain itself reads too low, so a median that falls among them is a lower limit.");
    }
    match &report.live_lines {
        Some(lines) if lines.column.is_none() && !lines.asked => notes.push(if lines.columns.is_empty() {
            "No plate map says which cells each well holds, so one line parts live from dead cells in all of them. That can be far off when the samples hold more than one cell line, because cell lines take up different amounts of the dye. Ask the person which wells hold which cell line. If there is more than one, undo, set them with apply_plate_map in a column named Cell line, and gate again."
        } else {
            "No column of the plate map is named as cell lines, so one line parts live from dead cells in all samples. If a column in live_lines says which cells a well holds, undo and gate again with it as cell_line_column."
        }),
        _ => {}
    }
    if report
        .live_lines
        .as_ref()
        .is_some_and(|lines| !lines.notes.is_empty())
    {
        notes.push("live_lines.notes says what holds for whole cell lines or for the plate, and samples are not in to_check for that alone. Tell the person each of them: where most cells took up the dye they count as dead, so the numbers of that line rest on the few cells that are left, and a dye that stained live cells would look the same.");
    }
    let by_well = wells_tell_apart(&rows);
    // The marks in the gate records are the ones of this review, and name
    // the population. Older ones of the sample are left out.
    let reviewed: Vec<SampleRow> = rows
        .iter()
        .filter(|row| report.review.iter().any(|entry| entry.sample == row.id))
        .cloned()
        .collect();
    let mut marked = marks(session, &reviewed, by_well)?;
    marked.retain(|mark| {
        report.review.iter().any(|entry| {
            entry.sample == mark.sample && entry.gate == mark.gate && entry.reason == mark.reason
        })
    });
    let to_check = grouped(&marked, by_well, 6_000);
    Ok(json!({
        "done": report.report.done,
        "label": report.report.label,
        "gated": report.gated,
        "populations_added": report.report.ids.len(),
        "steps_placed": placed,
        "notes": notes,
        "used_a_shared_gate": report.shared,
        "to_check": to_check,
        "live_gate_set_by_width": report.lone,
        "live_gate_set_by_other_samples": report.borrowed,
        "cells_off_scale": report.off_scale.iter().map(|off| json!({
            "cells": off.cells,
            "kept_as_live": off.kept,
            "samples": off.samples,
            "off_scale_in": off.detectors,
            "dye_read_on": off.read_on,
            "live_gate_is_on": off.parameter,
        })).collect::<Vec<Value>>(),
        "live_lines": report.live_lines.as_ref().map(|lines| json!({
            "by": lines.column,
            "plate_map_columns": lines.columns,
            "samples_without_value": lines.unnamed,
            "notes": shortened(lines.notes.iter().map(|note| json!(note)).collect(), 6_000),
            "lines": shortened(lines.lines.iter().map(|line| json!(line)).collect(), 4_000),
        })),
        "skipped": {
            "count": report.skipped.len(),
            "samples": shortened(report.skipped.iter().map(|sample| json!(sample)).collect(), 6_000),
        },
    }))
}

/// The usual steps for these samples, from the first one that has the most
/// of them: a blank or a control may lack the matrix the others have.
fn usual(
    session: &Session,
    samples: &[u64],
    tightness: AutoTightness,
) -> Result<(u64, Vec<ParameterRow>, Vec<AutoStepSpec>), AppError> {
    let mut best: Option<(u64, Vec<ParameterRow>, Vec<AutoStepSpec>)> = None;
    for &id in samples {
        let parameters = session.parameter_rows(id)?;
        let steps = usual_steps(&parameters, tightness);
        let whole = steps.len() == 3;
        if best.as_ref().is_none_or(|(_, _, most)| steps.len() > most.len()) {
            best = Some((id, parameters, steps));
        }
        if whole {
            break;
        }
    }
    best.filter(|(_, _, steps)| !steps.is_empty()).ok_or_else(|| {
        AppError::invalid(
            "FlowGo found no scatter or viability parameter by name. Give like and steps, with positions from sample_parameters.",
        )
    })
}

/// A sample's populations as paths of names, parents before children.
pub(super) fn paths(session: &Session, sample: u64) -> Result<Vec<(u64, Vec<String>)>, AppError> {
    let sample = session.sampled(sample)?;
    let mut found: Vec<(u64, Vec<String>)> = Vec::new();
    let mut waiting: Vec<_> = sample.def.iter().flat_map(|def| def.populations()).collect();
    // Ids follow the order of making, and a population can be moved under a
    // later one, so go round until no more find their parent.
    loop {
        let before = waiting.len();
        waiting.retain(|(id, population)| {
            let above = match population.parent {
                None => Vec::new(),
                Some(parent) => match found.iter().find(|(id, _)| *id == parent.0) {
                    Some((_, path)) => path.clone(),
                    None => return true,
                },
            };
            let path = above.into_iter().chain([population.name.clone()]).collect();
            found.push((id.0, path));
            false
        });
        if waiting.len() == before || waiting.is_empty() {
            return Ok(found);
        }
    }
}

/// Whether nothing in `all` lies inside `path`.
pub(super) fn innermost(path: &[String], all: &[Vec<String>]) -> bool {
    !all.iter()
        .any(|other| other.len() > path.len() && other.starts_with(path))
}

/// The conditions `results_table` is asked to put the samples into. A name
/// or a control that no sample holds is refused, with those there are.
pub(super) fn conditions(
    rows: &[SampleRow],
    arguments: &mut Map<String, Value>,
) -> Result<Option<Conditions>, AppError> {
    let mut take = |key: &str| arguments.remove(key).filter(|value| !value.is_null());
    let by = take("by");
    let mut compare = Map::new();
    for (key, name) in [
        ("control_column", "column"),
        ("control", "control"),
        ("controls", "controls"),
        ("within", "within"),
        ("compare_as", "as"),
        ("compare_counts", "counts"),
    ] {
        compare.extend(take(key).map(|value| (name.to_owned(), value)));
    }
    let Some(by) = by else {
        return if compare.is_empty() {
            Ok(None)
        } else {
            Err(AppError::invalid(
                "Conditions are compared with a control, so say in by which plate-map columns make a condition.",
            ))
        };
    };
    if !compare.is_empty() && !(compare.contains_key("column") && compare.contains_key("control")) {
        return Err(AppError::invalid(
            "A comparison needs both control_column and control, the value that marks the control.",
        ));
    }
    let mut asked = json!({ "by": by });
    if !compare.is_empty() {
        asked["compare"] = Value::Object(compare);
    }
    let Some(conditions) = conditions::checked(serde_json::from_value(asked)?)? else {
        return Ok(None);
    };
    let held = label_names(rows.iter().flat_map(|row| row.labels.keys()));
    let lower = |name: &String| name.to_lowercase();
    for name in &conditions.by {
        if !held.iter().any(|other| lower(other) == lower(name)) {
            return Err(AppError::invalid(if held.is_empty() {
                "The samples hold nothing yet, so there are no conditions. Set a plate map first with apply_plate_map.".to_owned()
            } else {
                format!(
                    "No sample holds a {name}. What a plate map says of them: {}.",
                    held.join(", ")
                )
            }));
        }
    }
    if let Some(compare) = &conditions.compare {
        let values: BTreeSet<&str> = rows
            .iter()
            .flat_map(|row| &row.labels)
            .filter(|(name, _)| lower(name) == lower(&compare.column))
            .map(|(_, value)| value.trim())
            .collect();
        for control in std::iter::once(&compare.control).chain(compare.controls.values().flatten()) {
            if !values.contains(control.as_str()) {
                let some: Vec<&str> = values.iter().copied().take(30).collect();
                return Err(AppError::invalid(format!(
                    "No sample has {control} as its {}. The values are: {}.",
                    compare.column,
                    some.join(", ")
                )));
            }
        }
    }
    Ok(Some(conditions))
}

/// `results_table`: the columns a plate's results usually have, for the
/// populations and stains the picked samples hold.
pub fn results_table(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let rows = picked(session, &mut arguments)?;
    let text = |arguments: &mut Map<String, Value>, key: &str| {
        arguments
            .remove(key)
            .and_then(|value| value.as_str().map(|text| text.trim().to_owned()))
            .filter(|text| !text.is_empty())
    };
    let name = text(&mut arguments, "name");
    let stat = text(&mut arguments, "stat").unwrap_or_else(|| "median".to_owned());
    if !["median", "geometric_mean", "mean"].contains(&stat.as_str()) {
        return Err(AppError::invalid(
            "stat is median, geometric_mean or mean. For other columns use create_table.",
        ));
    }

    let conditions = conditions(&rows, &mut arguments)?;

    let mut populations: Vec<Vec<String>> = Vec::new();
    // Those that hold the cells brighter than a control: their share goes
    // beside the stain, and the stain is read in the population above.
    let mut positive: Vec<Vec<String>> = Vec::new();
    let mut ungated = 0;
    // The parameters with a stain's result, by short name.
    let mut stains: Vec<(String, Option<String>)> = Vec::new();
    let mut unmixed = false;
    let mut plain: Vec<(String, Option<String>)> = Vec::new();
    for row in &rows {
        let found = paths(session, row.id)?;
        ungated += usize::from(found.is_empty());
        let above_control = session.positive_gates(&session.sampled(row.id)?)?;
        for (id, path) in found {
            let list = if above_control.contains(&id) {
                &mut positive
            } else {
                &mut populations
            };
            if !list.contains(&path) {
                list.push(path);
            }
        }
        for parameter in session.parameter_rows(row.id)? {
            let known = (parameter.name.clone(), parameter.label.clone());
            if parameter.calculated {
                unmixed = true;
                if !glow(&known.0, known.1.as_deref()) && !stains.contains(&known) {
                    stains.push(known);
                }
            } else if labelled_detector(&known.0, known.1.as_deref()) && !plain.contains(&known) {
                plain.push(known);
            }
        }
    }
    if populations.is_empty() {
        return Err(AppError::invalid(
            "These samples have no gates yet, so there is nothing to tabulate. Gate them first with auto_gate_samples.",
        ));
    }
    let mut notes = Vec::new();
    if !unmixed {
        stains = plain;
        notes.push(if stains.is_empty() {
            "The samples have no matrix and no labelled detector, so the table has counts and percentages only.".to_owned()
        } else {
            "The samples have no matrix: the stain columns are detector values, not unmixed ones.".to_owned()
        });
    }
    if ungated > 0 {
        notes.push(format!(
            "{ungated} of the samples have no gates: {}.",
            if conditions.is_some() {
                "they are in no row"
            } else {
                "their cells stay empty"
            }
        ));
    }

    let column = |path: &[String], stat: &str, parameter: Option<&str>| ColumnRecord {
        value: ColumnSpec::Statistic {
            path: path.to_vec(),
            stat: stat.to_owned(),
            parameter: parameter.map(str::to_owned),
            percentile: None,
            of: None,
        },
        rename: None,
        hidden: false,
    };
    let positive_shown: Vec<String> = positive.iter().map(|path| path.join("/")).collect();
    let held = label_names(rows.iter().flat_map(|row| row.labels.keys()));
    let mut columns: Vec<ColumnRecord> = held
        .iter()
        .filter(|_| conditions.is_none())
        .map(|name| ColumnRecord::keyword(name))
        .collect();
    for path in &populations {
        columns.push(column(path, "count", None));
        columns.push(column(path, "freq_parent", None));
    }
    for path in populations.iter().filter(|path| innermost(path, &populations)) {
        for (parameter, label) in &stains {
            columns.push(column(path, &stat, Some(parameter)));
            let gate = positive_name(label.as_deref().unwrap_or(parameter));
            let (own, others): (Vec<_>, Vec<_>) = positive
                .into_iter()
                .partition(|other| other.split_last() == Some((&gate, path.as_slice())));
            positive = others;
            columns.extend(own.iter().map(|own| column(own, "freq_parent", None)));
        }
    }
    columns.extend(positive.iter().map(|other| column(other, "freq_parent", None)));
    if columns.len() > MAX_COLUMNS {
        notes.push(format!(
            "The table would have {} columns; only the first {MAX_COLUMNS} were made. Use create_table to choose the ones that matter.",
            columns.len()
        ));
        columns.truncate(MAX_COLUMNS);
    }
    let made = columns.len();
    let report = session.create_table(CreateTable {
        name,
        columns,
        conditions: conditions.clone(),
    })?;
    Ok(json!({
        "done": report.done,
        "label": report.label,
        "table": report.ids.first(),
        "columns": made,
        "plate_map": held,
        "one_row_per": conditions.as_ref().map_or_else(|| json!("sample"), |conditions| json!(conditions)),
        "populations": populations.iter().map(|path| path.join("/")).collect::<Vec<_>>(),
        "percent_positive": positive_shown,
        "stat": stat,
        "stains": stains
            .iter()
            .map(|(name, label)| match label {
                Some(label) => format!("{name} ({label})"),
                None => name.clone(),
            })
            .collect::<Vec<_>>(),
        "notes": notes,
        "next": "Read it with preview_table, page by page, or write it with export_table: give this table as id and pick the same samples.",
    }))
}

/// The cells of a row, with what rests on cells off scale said in the text.
fn marked_cells(row: &PreviewRow) -> Vec<String> {
    let mut cells = row.cells.clone();
    for mark in &row.marks {
        if let Some(cell) = cells.get_mut(mark.cell).filter(|cell| !cell.is_empty()) {
            *cell = marked_text(cell, mark);
        }
    }
    cells
}

/// `preview_table`: one page of a table's rows. The Mean and SD rows stand
/// apart and always cover the whole table, so every page is computed from
/// all of it. A table by condition has one row per condition instead.
pub fn table_page(preview: TablePreview, arguments: &Map<String, Value>) -> Value {
    if !preview.places.is_empty() {
        return condition_page(preview, arguments);
    }
    let (rows, summary): (Vec<_>, Vec<_>) = preview.rows.into_iter().partition(|row| row.sample.is_some());
    let total = rows.len();
    let (rows, offset) = page(rows, arguments, TABLE_PAGE);
    let mut rows: Vec<Value> = rows
        .iter()
        .map(|row| json!({ "sample": row.sample, "label": row.label, "cells": marked_cells(row) }))
        .collect();
    let summary: Vec<Value> = summary
        .iter()
        .map(|row| json!({ "label": row.label, "cells": row.cells }))
        .collect();
    let headers = json!(preview.headers);
    let taken = headers.to_string().len()
        + json!(summary).to_string().len()
        + json!(preview.problems).to_string().len();
    fitting(&mut rows, ROOM.saturating_sub(taken));
    let end = offset + rows.len();
    let mut reply = json!({
        "samples": preview.samples,
        "offset": offset,
        "next_offset": (end < total).then_some(end),
        "headers": headers,
        "rows": rows,
        "summary_of_all_rows": summary,
        "problems": preview.problems,
    });
    if let Some(note) = &preview.off_scale {
        reply["off_scale"] = json!(note);
    }
    if preview.cut {
        reply["note"] = json!(format!(
            "Only the first {total} samples can be read here, and the summary covers only those. export_table writes them all."
        ));
    }
    reply
}

fn condition_page(preview: TablePreview, arguments: &Map<String, Value>) -> Value {
    let total = preview.rows.len();
    let (rows, offset) = page(preview.rows, arguments, TABLE_PAGE);
    let mut rows: Vec<Value> = rows.iter().map(|row| json!(marked_cells(row))).collect();
    let headers = json!(preview.headers);
    let taken = headers.to_string().len() + json!(preview.problems).to_string().len();
    fitting(&mut rows, ROOM.saturating_sub(taken));
    let end = offset + rows.len();
    let mut reply = json!({
        "samples": preview.samples,
        "conditions": total,
        "offset": offset,
        "next_offset": (end < total).then_some(end),
        "headers": headers,
        "rows": rows,
        "problems": preview.problems,
    });
    if let Some(note) = &preview.off_scale {
        reply["off_scale"] = json!(note);
    }
    if preview.cut {
        reply["note"] = json!(format!(
            "Only the first {total} conditions can be read here. export_table writes them all."
        ));
    }
    reply
}

/// The gates `check_plate` names to open first.
const OPEN_FIRST: usize = 8;

/// A gate marked as worth a look, as `check_plate` groups it.
struct Marked {
    sample: u64,
    name: String,
    /// The well, or the sample's name where wells do not tell samples apart.
    place: String,
    population: u64,
    gate: String,
    reason: String,
    effect: Option<GateEffect>,
}

/// A reason without its percentages, and those percentages: two gates are
/// marked for the same reason when only these differ. Works on the sentence
/// because that is what a gate's record keeps.
fn percentages(reason: &str) -> (Vec<&str>, Vec<u64>) {
    let (mut texts, mut numbers) = (Vec::new(), Vec::new());
    let (mut from, mut at) = (0, 0);
    while let Some(sign) = reason[at..].find('%').map(|found| at + found) {
        at = sign + 1;
        let start = reason[from..sign]
            .rfind(|c: char| !c.is_ascii_digit())
            .map_or(from, |last| {
                from + last + reason[from + last..].chars().next().map_or(1, char::len_utf8)
            });
        if let Ok(number) = reason[start..sign].parse() {
            texts.push(&reason[from..start]);
            numbers.push(number);
            from = sign;
        }
    }
    texts.push(&reason[from..]);
    (texts, numbers)
}

/// The marked gates by gate and reason, in the order they come in: a group
/// stands where its first gate does.
fn by_reason(marked: &[Marked]) -> Vec<Value> {
    type Group<'a> = ((&'a str, Vec<&'a str>), Vec<(&'a Marked, Vec<u64>)>);
    let mut groups: Vec<Group<'_>> = Vec::new();
    for mark in marked {
        let (texts, numbers) = percentages(&mark.reason);
        let key = (mark.gate.as_str(), texts);
        match groups.iter_mut().find(|(known, _)| *known == key) {
            Some((_, members)) => members.push((mark, numbers)),
            None => groups.push((key, vec![(mark, numbers)])),
        }
    }
    let room = 3_500 / groups.len().max(1);
    groups
        .iter()
        .map(|((gate, texts), members)| {
            let mut reason = String::new();
            for (at, text) in texts.iter().enumerate() {
                reason.push_str(text);
                let values = || members.iter().filter_map(|(_, numbers)| numbers.get(at));
                if let (Some(low), Some(high)) = (values().min(), values().max()) {
                    reason.push_str(&low.to_string());
                    if low < high {
                        reason.push_str(&format!(" to {high}"));
                    }
                }
            }
            json!({
                "gate": gate,
                "reason": reason,
                "count": members.len(),
                "all": shortened(
                    members
                        .iter()
                        .map(|(mark, _)| json!([mark.sample, mark.place, mark.population]))
                        .collect(),
                    room,
                ),
            })
        })
        .collect()
}

/// Whether every sample has a well of its own, so that the well names it.
fn wells_tell_apart(rows: &[SampleRow]) -> bool {
    let mut wells: Vec<&str> = rows.iter().filter_map(|row| row.well.as_deref()).collect();
    wells.sort_unstable();
    wells.dedup();
    wells.len() == rows.len()
}

/// The marked automatic gates of these samples that are as FlowGo placed
/// them, the ones that change the results most first.
fn marks(session: &Session, rows: &[SampleRow], by_well: bool) -> Result<Vec<Marked>, AppError> {
    let found = session.doubtful_gates(&DoubtfulArgs {
        samples: Some(rows.iter().map(|row| row.id).collect()),
        effects: true,
    })?;
    Ok(found
        .into_iter()
        .filter_map(|mark| {
            let row = rows.iter().find(|row| row.id == mark.sample)?;
            Some(Marked {
                sample: row.id,
                name: row.name.clone(),
                place: row.well.as_ref().filter(|_| by_well).unwrap_or(&row.name).clone(),
                population: mark.population,
                gate: mark.gate,
                reason: mark.reason,
                effect: mark.effect,
            })
        })
        .collect())
}

/// Marked gates as a reply lists them, in the order to look at them.
fn grouped(marked: &[Marked], by_well: bool, room: usize) -> Value {
    json!({
        "count": marked.len(),
        "open_first": marked
            .iter()
            .take(OPEN_FIRST)
            .map(|mark| {
                json!({
                    "sample": mark.sample, "name": mark.name, "population": mark.population,
                    "gate": mark.gate, "reason": mark.reason,
                    "changes": mark.effect.as_ref().map(GateEffect::sentence),
                })
            })
            .collect::<Vec<_>>(),
        "groups": shortened(by_reason(marked), room),
        "all_lists": ["sample", if by_well { "well" } else { "name" }, "population"],
    })
}

/// `check_plate`: what of the picked samples a person should look at.
pub fn check_plate(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let rows = picked(session, &mut arguments)?;
    let ids: Vec<u64> = rows.iter().map(|row| row.id).collect();

    let mut matrices = Vec::new();
    let mut with_matrix: Vec<u64> = Vec::new();
    let mut doubtful = 0;
    for matrix in session.comp_list()? {
        let users: Vec<u64> = matrix
            .samples
            .iter()
            .copied()
            .filter(|id| ids.contains(id))
            .collect();
        if users.is_empty() {
            continue;
        }
        let stored = session.comp_get(&MatrixArgs { id: matrix.id })?;
        let quality = stored.setup.and_then(|setup| setup.quality);
        let mut reply = json!({ "id": matrix.id, "name": matrix.name, "samples": users.len() });
        match quality {
            Some(quality) => {
                let light = quality.unexplained.as_ref().map(|light| {
                    json!({ "samples": light.samples.len(), "of": light.looked_at, "detectors": light.detectors })
                });
                // Which samples matters here: the others are not touched.
                let low = quality.reads_low.as_ref().and_then(|low| {
                    let here: Vec<Value> = low
                        .samples
                        .iter()
                        .filter(|low| ids.contains(&low.sample))
                        .map(|low| json!(low))
                        .collect();
                    (!here.is_empty()).then(|| {
                        json!({
                            "count": here.len(),
                            "samples": shortened(here, 1_500),
                            "detectors": low.detectors,
                            "stains_too_low": low.stains,
                        })
                    })
                });
                doubtful += usize::from(
                    quality.grade != "good"
                        || light.is_some()
                        || low.is_some()
                        || !quality.wrong_color.is_empty(),
                );
                reply["grade"] = json!(quality.grade);
                reply["stains"] = quality
                    .stains
                    .iter()
                    .map(|stain| json!({ "stain": stain.stain, "grade": stain.grade, "reasons": stain.reasons }))
                    .collect();
                if !quality.wrong_color.is_empty() {
                    reply["refused_for_wrong_color"] = json!(quality.wrong_color);
                }
                reply["light_no_row_explains"] = json!(light);
                reply["detectors_below_zero"] = json!(low);
                reply["checked_for_unexplained_light"] = json!(quality.samples_checked.is_some());
            }
            None => {
                reply["grade"] = Value::Null;
                reply["note"] = json!(
                    "No quality figures are kept with this matrix: it was not built here from controls."
                );
            }
        }
        with_matrix.extend(users);
        matrices.push(reply);
    }

    let by_well = wells_tell_apart(&rows);
    let present: Vec<SampleRow> = rows.iter().filter(|row| !row.missing).cloned().collect();
    let marked = marks(session, &present, by_well)?;
    let mut moved = 0;
    let (mut ungated, mut few, mut problems) = (Vec::new(), Vec::new(), Vec::new());
    let mut resting: Vec<(RestingMedian, Value)> = Vec::new();
    for row in &rows {
        if row.missing {
            problems.push(
                json!({ "sample": row.id, "name": row.name, "problem": "The file is not where it was." }),
            );
            continue;
        }
        let known = paths(session, row.id)?;
        if known.is_empty() {
            ungated.push(json!(row.id));
            continue;
        }
        moved += session
            .auto_marks(row.id)?
            .iter()
            .filter(|mark| mark.changed)
            .count();
        let tree = session.gate_tree(row.id)?;
        if let Some(problem) = tree.problem.clone().or_else(|| {
            tree.populations
                .iter()
                .find_map(|p| p.problem.as_ref().map(|why| format!("{}: {why}", p.name)))
        }) {
            problems.push(json!({ "sample": row.id, "name": row.name, "problem": problem }));
        }
        // Few positive cells are a result, not a doubt.
        let sampled = session.sampled(row.id)?;
        let positive = session.positive_gates(&sampled)?;
        let known: Vec<_> = known
            .into_iter()
            .filter(|(id, _)| !positive.contains(id))
            .collect();
        let all: Vec<Vec<String>> = known.iter().map(|(_, path)| path.clone()).collect();
        let mut read = Vec::new();
        for (id, path) in known.iter().filter(|(_, path)| innermost(path, &all)) {
            let count = tree
                .populations
                .iter()
                .find(|population| population.id == *id)
                .and_then(|population| population.count);
            read.extend(count.map(|count| (*id, count)));
            if let Some(count) = count.filter(|count| *count < FEW_EVENTS) {
                few.push(json!({ "sample": row.id, "name": row.name, "population": path.join("/"), "events": count }));
            }
        }
        // A sample whose gates or file have a problem is named above.
        for median in session.resting_medians(&sampled, &read).unwrap_or_default() {
            let path = known.iter().find(|(id, _)| *id == median.population);
            let place = if by_well { row.well.as_ref() } else { None };
            let said = json!({
                "sample": row.id,
                (if by_well { "well" } else { "name" }): place.unwrap_or(&row.name),
                "population": path.map(|(_, path)| path.join("/")),
                "stain": median.stain,
                "median": median.median.map(|value| format!(
                    "{}{}",
                    median.share.limit.map(|limit| format!("{} ", limit.sign())).unwrap_or_default(),
                    brief(value)
                )),
                "percent_off_scale": median.share.percent.round(),
                "events": median.events,
            });
            resting.push((median, said));
        }
    }
    let live_notes = session.live_notes(&LiveNotesArgs {
        samples: Some(ids.clone()),
    })?;
    let bare: Vec<Value> = ids
        .iter()
        .filter(|id| !with_matrix.contains(id))
        .map(|id| json!(id))
        .collect();
    let list = |rows: Vec<Value>, room: usize| json!({ "count": rows.len(), "list": shortened(rows, room) });
    resting.sort_by(|(a, _), (b, _)| order(a, b));
    let limited = resting
        .iter()
        .filter(|(median, _)| median.share.limit.is_some())
        .count();
    let resting: Vec<Value> = resting.into_iter().map(|(_, said)| said).collect();
    let clear = doubtful == 0
        && resting.is_empty()
        && marked.is_empty()
        && live_notes.is_empty()
        && ungated.is_empty()
        && few.is_empty()
        && problems.is_empty()
        && bare.is_empty();
    Ok(json!({
        "samples": rows.len(),
        "nothing_to_look_at": clear,
        "matrices": matrices,
        "without_matrix": list(bare, 1_500),
        "without_gates": list(ungated, 1_500),
        "gates_to_look_at": grouped(&marked, by_well, 8_000),
        "marked_gates_changed_since": moved,
        "live_gates_of_whole_cell_lines": shortened(
            live_notes
                .iter()
                .map(|held| json!({ "note": held.note, "samples": held.samples.len() }))
                .collect(),
            6_000,
        ),
        "few_events": { "fewer_than": FEW_EVENTS, "count": few.len(), "list": shortened(few, 4_000) },
        "medians_resting_on_cells_off_scale": {
            "from_percent": WORTH_SAYING,
            "count": resting.len(),
            "only_limits": limited,
            "list": shortened(resting, 4_000),
        },
        "problems": list(problems, 3_000),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::PreviewRow;

    fn marked(sample: u64, gate: &str, reason: &str) -> Marked {
        Marked {
            sample,
            name: format!("Sample {sample}"),
            place: format!("A{sample}"),
            population: 10 * sample,
            gate: gate.to_owned(),
            reason: reason.to_owned(),
            effect: None,
        }
    }

    #[test]
    fn marked_gates_group_by_gate_and_reason() {
        let keeps =
            |share: u64| format!("The gate keeps {share}% of the events, against 80% in the middle sample.");
        let groups = by_reason(&[
            marked(
                1,
                "Cells",
                "Its cells scatter light unlike those of any other sample.",
            ),
            marked(2, "Cells", &keeps(30)),
            marked(3, "Cells", &keeps(9)),
            marked(4, "Live", &keeps(20)),
            marked(5, "Cells", &keeps(41)),
            marked(6, "Cells", &keeps(12)),
        ]);
        // Groups and their gates stay in the order the gates come in.
        let counts: Vec<_> = groups
            .iter()
            .map(|group| group["count"].as_u64().unwrap())
            .collect();
        assert_eq!(counts, [1, 4, 1]);
        assert_eq!(
            groups[1]["reason"],
            "The gate keeps 9 to 41% of the events, against 80% in the middle sample."
        );
        assert_eq!(
            groups[1]["all"],
            json!([[2, "A2", 20], [3, "A3", 30], [5, "A5", 50], [6, "A6", 60]])
        );
        // A reason alone keeps its own words.
        assert_eq!(groups[2]["reason"], keeps(20));
    }

    #[test]
    fn only_percentages_are_taken_out_of_a_reason() {
        let odd = "é5% of Peak 2 has fewer than 100 events, % and 12%";
        assert_eq!(
            percentages(odd),
            (
                vec!["é", "% of Peak 2 has fewer than 100 events, % and ", "%"],
                vec![5, 12]
            )
        );
    }

    #[test]
    fn a_wide_table_comes_in_pages_that_are_never_cut() {
        let cells = |at: usize| vec![format!("{at}.123456"); 120];
        let preview = || TablePreview {
            headers: vec!["Cells/Single Cells/Live | Median (PE)".to_owned(); 120],
            rows: (0..96)
                .map(|at| PreviewRow {
                    sample: Some(at as u64),
                    label: format!("Sample {at}"),
                    cells: cells(at),
                    holds: None,
                    marks: Vec::new(),
                })
                .chain(["Mean", "SD"].map(|label| PreviewRow {
                    sample: None,
                    label: label.to_owned(),
                    cells: cells(1),
                    holds: None,
                    marks: Vec::new(),
                }))
                .collect(),
            samples: 96,
            cut: false,
            problems: Vec::new(),
            places: Vec::new(),
            off_scale: None,
        };
        let (mut seen, mut offset, mut pages) = (Vec::new(), json!(0), 0);
        while !offset.is_null() {
            let arguments = Map::from_iter([("offset".to_owned(), offset)]);
            let reply = table_page(preview(), &arguments);
            assert!(reply.to_string().len() < 20_000, "{}", reply.to_string().len());
            assert_eq!(reply["summary_of_all_rows"][0]["label"], "Mean");
            for row in reply["rows"].as_array().unwrap() {
                seen.push(row["sample"].as_u64().unwrap());
            }
            offset = reply["next_offset"].clone();
            pages += 1;
        }
        assert_eq!(seen, (0..96).collect::<Vec<u64>>());
        assert!(pages > 1);
    }
}
