//! The tools that each do one whole step of a plate: its gates, its results
//! table and the check of what was done.
//!
//! FlowGo makes the choices here by fixed rules (the axes of the gates, the
//! columns of the table, what counts as worth a look), so the same plate
//! gives the same answer whichever model calls the tool.

use flowgo_comp::autofluor::{AF_INDEX_OUTPUT, AF_OUTPUT};
use flowgo_comp::{Output, is_autofluorescence};
use serde_json::{Map, Value, json};

use super::plates::{pick, picks, shortened};
use crate::auto::{AutoStepSpec, AutoTightness, ParameterRow, usual_steps};
use crate::comp::MatrixArgs;
use crate::tables::{ColumnRecord, ColumnSpec, CreateTable};
use crate::{AppError, SampleRow, Session};

/// A population with fewer events than this gives shaky statistics.
/// FlowGo's own limit.
const FEW_EVENTS: u64 = 100;

/// The most columns `results_table` makes.
const MAX_COLUMNS: usize = 120;

/// The samples a step is for, which the caller must have named.
fn picked(session: &Session, arguments: &mut Map<String, Value>) -> Result<Vec<SampleRow>, AppError> {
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
    let report = session.auto_plate(serde_json::from_value(Value::Object(arguments))?)?;
    Ok(json!({
        "done": report.report.done,
        "label": report.report.label,
        "gated": report.gated,
        "populations_added": report.report.ids.len(),
        "steps_placed": placed,
        "notes": notes,
        "used_a_shared_gate": report.shared,
        "to_check": {
            "count": report.review.len(),
            "gates": shortened(report.review.iter().map(|entry| json!(entry)).collect(), 6_000),
        },
        "live_gate_set_by_width": report.lone,
        "live_gate_set_by_other_samples": report.borrowed,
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
fn paths(session: &Session, sample: u64) -> Result<Vec<(u64, Vec<String>)>, AppError> {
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

/// Whether a calculated parameter is the cells' own glow and not a stain.
fn glow((name, label): &(String, Option<String>)) -> bool {
    name == AF_OUTPUT
        || name == AF_INDEX_OUTPUT
        || label
            .as_ref()
            .is_some_and(|label| is_autofluorescence(&Output::labelled(name.as_str(), label.as_str())))
}

/// Whether nothing in `all` lies inside `path`.
fn innermost(path: &[String], all: &[Vec<String>]) -> bool {
    !all.iter()
        .any(|other| other.len() > path.len() && other.starts_with(path))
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

    let mut populations: Vec<Vec<String>> = Vec::new();
    let mut ungated = 0;
    // The parameters with a stain's result, by short name.
    let mut stains: Vec<(String, Option<String>)> = Vec::new();
    let mut unmixed = false;
    let mut plain: Vec<(String, Option<String>)> = Vec::new();
    for row in &rows {
        let found = paths(session, row.id)?;
        ungated += usize::from(found.is_empty());
        for (_, path) in found {
            if !populations.contains(&path) {
                populations.push(path);
            }
        }
        for parameter in session.parameter_rows(row.id)? {
            let scatter = parameter.name.to_ascii_uppercase();
            let known = (parameter.name.clone(), parameter.label.clone());
            if parameter.calculated {
                unmixed = true;
                if !glow(&known) && !stains.contains(&known) {
                    stains.push(known);
                }
            } else if known.1.as_deref().is_some_and(|label| !label.trim().is_empty())
                && scatter.ends_with("-A")
                && !scatter.starts_with("FS")
                && !scatter.starts_with("SS")
                && !plain.contains(&known)
            {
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
            "{ungated} of the samples have no gates: their cells stay empty."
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
    let mut columns = Vec::new();
    for path in &populations {
        columns.push(column(path, "count", None));
        columns.push(column(path, "freq_parent", None));
    }
    for path in populations.iter().filter(|path| innermost(path, &populations)) {
        for (parameter, _) in &stains {
            columns.push(column(path, &stat, Some(parameter)));
        }
    }
    if columns.len() > MAX_COLUMNS {
        notes.push(format!(
            "The table would have {} columns; only the first {MAX_COLUMNS} were made. Use create_table to choose the ones that matter.",
            columns.len()
        ));
        columns.truncate(MAX_COLUMNS);
    }
    let made = columns.len();
    let report = session.create_table(CreateTable { name, columns })?;
    Ok(json!({
        "done": report.done,
        "label": report.label,
        "table": report.ids.first(),
        "columns": made,
        "populations": populations.iter().map(|path| path.join("/")).collect::<Vec<_>>(),
        "stat": stat,
        "stains": stains
            .iter()
            .map(|(name, label)| match label {
                Some(label) => format!("{name} ({label})"),
                None => name.clone(),
            })
            .collect::<Vec<_>>(),
        "notes": notes,
        "next": "Read it with preview_table or write it with export_table: give this table as id and pick the same samples.",
    }))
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
                doubtful += usize::from(quality.grade != "good" || light.is_some());
                reply["grade"] = json!(quality.grade);
                reply["stains"] = quality
                    .stains
                    .iter()
                    .map(|stain| json!({ "stain": stain.stain, "grade": stain.grade, "reasons": stain.reasons }))
                    .collect();
                reply["light_no_row_explains"] = json!(light);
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

    let (mut marked, mut moved) = (Vec::new(), 0);
    let (mut ungated, mut few, mut problems) = (Vec::new(), Vec::new(), Vec::new());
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
        for mark in session.auto_marks(row.id)? {
            if mark.changed {
                moved += 1;
            } else {
                marked.push(json!({
                    "sample": row.id, "name": row.name, "population": mark.population,
                    "gate": mark.gate, "reason": mark.reason,
                }));
            }
        }
        let tree = session.gate_tree(row.id)?;
        if let Some(problem) = tree
            .problem
            .as_ref()
            .or_else(|| tree.populations.iter().find_map(|p| p.problem.as_ref()))
        {
            problems.push(json!({ "sample": row.id, "name": row.name, "problem": problem }));
        }
        let all: Vec<Vec<String>> = known.iter().map(|(_, path)| path.clone()).collect();
        for (id, path) in known.iter().filter(|(_, path)| innermost(path, &all)) {
            let count = tree
                .populations
                .iter()
                .find(|population| population.id == *id)
                .and_then(|population| population.count);
            if let Some(count) = count.filter(|count| *count < FEW_EVENTS) {
                few.push(json!({ "sample": row.id, "name": row.name, "population": path.join("/"), "events": count }));
            }
        }
    }
    let bare: Vec<Value> = ids
        .iter()
        .filter(|id| !with_matrix.contains(id))
        .map(|id| json!(id))
        .collect();
    let list = |rows: Vec<Value>, room: usize| json!({ "count": rows.len(), "list": shortened(rows, room) });
    let clear = doubtful == 0
        && marked.is_empty()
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
        "gates_to_look_at": list(marked, 7_000),
        "marked_gates_changed_since": moved,
        "few_events": { "fewer_than": FEW_EVENTS, "count": few.len(), "list": shortened(few, 4_000) },
        "problems": list(problems, 3_000),
    }))
}
