//! The tools that work on many samples at once: short lists, a plate's
//! gates in one reply, and compensation from controls.
//!
//! A plate has 96 or 384 wells and a workspace can hold several, so every
//! reply here is a table with one short row per sample, cut into pages, and
//! every tool that takes samples also takes a plate, a group or a part of
//! the file name in their place.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::tools::HELD;
use crate::comp::{
    ApplyArgs, AssignArgs, ChannelArgs, CompReport, ControlSpec, LeftOut, Method, Preview, RunArgs, Setup,
};
use crate::controlmap::{ProposeArgs, ProposeBy, Proposed, UnmixArgs};
use crate::{AppError, SampleRow, Session};

/// The rows of a list reply, unless the caller asks for fewer or more.
const LIST_PAGE: usize = 300;
/// The rows of a plate overview, which are longer.
const OVERVIEW_PAGE: usize = 100;
/// The most rows of any page.
const MAX_PAGE: usize = 500;
/// The characters the rows of one reply may take. A page ends early when
/// its rows are long, so that no reply is ever cut in the middle.
pub(super) const ROOM: usize = 18_000;
/// The fields `list_samples` adds on request.
pub const EXTRA_FIELDS: [&str; 8] = [
    "path",
    "bytes",
    "panel",
    "cytometer",
    "date",
    "parameters",
    "missing",
    "plate_map",
];

pub(super) fn text_of<'a>(arguments: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn number_of(arguments: &Map<String, Value>, key: &str) -> Option<usize> {
    arguments
        .get(key)
        .and_then(Value::as_u64)
        .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
}

fn id_list(value: &Value, what: &str) -> Result<Vec<u64>, AppError> {
    value
        .as_array()
        .and_then(|items| items.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>())
        .ok_or_else(|| AppError::invalid(format!("{what} must be a list of sample ids.")))
}

/// Whether the arguments pick samples by `samples`, `plate`, `group` or
/// `name_contains`.
pub fn picks(arguments: &Map<String, Value>) -> bool {
    ["samples", "plate", "group", "name_contains"]
        .iter()
        .any(|key| arguments.get(*key).is_some_and(|value| !value.is_null()))
}

/// Takes the picking arguments out and returns the samples they name, in
/// the workspace's order: the ids in `samples`, narrowed by `plate` (the
/// file's plate name), `group` (a group's id) and `name_contains` (a part of
/// the file name), whichever are given. With none of them, every sample.
pub fn pick(session: &Session, arguments: &mut Map<String, Value>) -> Result<Vec<SampleRow>, AppError> {
    let ids = match arguments.remove("samples") {
        Some(Value::Null) | None => None,
        Some(value) => Some(id_list(&value, "samples")?),
    };
    let plate = arguments
        .remove("plate")
        .and_then(|v| v.as_str().map(|s| s.trim().to_lowercase()))
        .filter(|s| !s.is_empty());
    let part = arguments
        .remove("name_contains")
        .and_then(|v| v.as_str().map(|s| s.trim().to_lowercase()))
        .filter(|s| !s.is_empty());
    let members = match arguments.remove("group") {
        Some(Value::Null) | None => None,
        Some(value) => {
            let id = value
                .as_u64()
                .ok_or_else(|| AppError::invalid("group must be a group's id from list_groups."))?;
            let group = session
                .groups()?
                .into_iter()
                .find(|group| group.id == id)
                .ok_or_else(|| AppError::not_found(format!("The workspace has no group {id}.")))?;
            Some(group.members)
        }
    };
    let rows = session.samples()?;
    if let Some(ids) = &ids
        && let Some(missing) = ids.iter().find(|id| !rows.iter().any(|row| row.id == **id))
    {
        return Err(AppError::not_found(format!(
            "The workspace has no sample {missing}."
        )));
    }
    Ok(rows
        .into_iter()
        .filter(|row| ids.as_ref().is_none_or(|ids| ids.contains(&row.id)))
        .filter(|row| members.as_ref().is_none_or(|ids| ids.contains(&row.id)))
        .filter(|row| {
            plate
                .as_ref()
                .is_none_or(|plate| row.plate.as_ref().is_some_and(|p| p.to_lowercase() == *plate))
        })
        .filter(|row| {
            part.as_ref()
                .is_none_or(|part| row.name.to_lowercase().contains(part))
        })
        .collect())
}

/// One page of `rows`, and the row it starts at.
pub(super) fn page<T>(rows: Vec<T>, arguments: &Map<String, Value>, usual: usize) -> (Vec<T>, usize) {
    let offset = number_of(arguments, "offset").unwrap_or(0).min(rows.len());
    let limit = number_of(arguments, "limit").unwrap_or(usual).clamp(1, MAX_PAGE);
    (rows.into_iter().skip(offset).take(limit).collect(), offset)
}

/// The first of `rows` that fit in `room` characters, at least one.
pub(super) fn fitting(rows: &mut Vec<Value>, room: usize) {
    let mut used = 0;
    let fit = rows
        .iter()
        .take_while(|row| {
            used += row.to_string().len() + 1;
            used <= room
        })
        .count();
    rows.truncate(fit.max(1));
}

/// A list that says how many entries it leaves out, for replies that name
/// samples one by one.
pub(super) fn shortened(mut rows: Vec<Value>, room: usize) -> Value {
    let total = rows.len();
    fitting(&mut rows, room);
    if rows.len() < total {
        let more = total - rows.len();
        rows.push(json!(format!("and {more} more")));
    }
    Value::Array(rows)
}

/// `list_samples`: a table with one short row per sample.
pub fn list_samples(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let extra: Vec<String> = match arguments.remove("fields") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(_) => return Err(AppError::invalid("fields must be a list of field names.")),
    };
    if let Some(unknown) = extra.iter().find(|field| !EXTRA_FIELDS.contains(&field.as_str())) {
        return Err(AppError::invalid(format!(
            "list_samples has no field {unknown}. The extra fields are {}.",
            EXTRA_FIELDS.join(", ")
        )));
    }
    let rows = pick(session, &mut arguments)?;
    // One column for each thing the samples hold, not one for all of them.
    let labels = if extra.iter().any(|field| field == "plate_map") {
        crate::platemap::label_names(rows.iter().flat_map(|row| row.labels.keys()))
    } else {
        Vec::new()
    };
    let extra: Vec<String> = extra.into_iter().filter(|field| field != "plate_map").collect();
    let total = rows.len();
    let events: u64 = rows.iter().map(|row| row.events).sum();
    let (rows, offset) = page(rows, &arguments, LIST_PAGE);
    let mut columns = vec!["id", "name", "well", "plate", "events"];
    columns.extend(extra.iter().map(String::as_str));
    columns.extend(labels.iter().map(String::as_str));
    let mut rows: Vec<Value> = rows
        .iter()
        .map(|row| {
            let mut cells = vec![
                json!(row.id),
                json!(row.name),
                json!(row.well),
                json!(row.plate),
                json!(row.events),
            ];
            for field in &extra {
                cells.push(match field.as_str() {
                    "path" => json!(row.path),
                    "bytes" => json!(row.bytes),
                    "panel" => json!(row.panel),
                    "cytometer" => json!(row.cytometer),
                    "date" => json!(row.date),
                    "parameters" => json!(row.parameters),
                    _ => json!(row.missing),
                });
            }
            cells.extend(labels.iter().map(|name| json!(row.label(name))));
            Value::Array(cells)
        })
        .collect();
    fitting(&mut rows, ROOM);
    let end = offset + rows.len();
    Ok(json!({
        "total": total,
        "events": events,
        "offset": offset,
        "next_offset": (end < total).then_some(end),
        "columns": columns,
        "rows": rows,
    }))
}

/// A sample of the overview: its row, its populations' values by column, and
/// why some cannot be evaluated.
type Gated = (SampleRow, Vec<(usize, Value)>, Option<String>);

/// `plate_gates`: every picked sample's populations with their counts, as
/// one table. A population is named by its path from the top, such as
/// `Cells/Single cells`, and is a column; a sample without it has no value
/// there.
pub fn plate_gates(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let percent = arguments
        .remove("percent")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let rows = pick(session, &mut arguments)?;
    let total = rows.len();
    let (rows, offset) = page(rows, &arguments, OVERVIEW_PAGE);
    let mut paths: Vec<String> = Vec::new();
    let mut found: Vec<Gated> = Vec::new();
    for row in rows {
        let tree = session.gate_tree(row.id)?;
        let mut by_id: Vec<(u64, String)> = Vec::new();
        let mut values = Vec::new();
        let mut problem = tree.problem.clone();
        for population in &tree.populations {
            let path = match population
                .parent
                .and_then(|parent| by_id.iter().find(|(id, _)| *id == parent))
            {
                Some((_, above)) => format!("{above}/{}", population.name),
                None => population.name.clone(),
            };
            by_id.push((population.id, path.clone()));
            if population.count.is_none() && problem.is_none() {
                problem = population.problem.as_ref().map(|why| format!("{path}: {why}"));
            }
            let column = paths.iter().position(|known| *known == path).unwrap_or_else(|| {
                paths.push(path);
                paths.len() - 1
            });
            let value = if percent {
                population
                    .of_parent
                    .map_or(Value::Null, |p| json!((p * 100.0).round() / 100.0))
            } else {
                json!(population.count)
            };
            values.push((column, value));
        }
        found.push((row, values, problem));
    }
    let mut table: Vec<Value> = found
        .iter()
        .map(|(row, values, _)| {
            let mut cells = vec![json!(row.id), json!(row.name), json!(row.well), json!(row.events)];
            let mut gates = vec![Value::Null; paths.len()];
            for (column, value) in values {
                gates[*column] = value.clone();
            }
            cells.extend(gates);
            Value::Array(cells)
        })
        .collect();
    fitting(&mut table, ROOM);
    // What is said about samples covers the rows of this page only.
    found.truncate(table.len());
    let ungated: Vec<u64> = found
        .iter()
        .filter(|(_, values, _)| values.is_empty())
        .map(|(row, _, _)| row.id)
        .collect();
    let problems: Vec<Value> = found
        .iter()
        .filter_map(|(row, _, problem)| {
            problem
                .as_ref()
                .map(|problem| json!({ "sample": row.id, "problem": problem }))
        })
        .collect();
    let end = offset + table.len();
    let mut columns: Vec<String> = ["id", "name", "well", "events"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    columns.extend(paths);
    Ok(json!({
        "total": total,
        "offset": offset,
        "next_offset": (end < total).then_some(end),
        "values": if percent { "percent of parent" } else { "events" },
        "columns": columns,
        "rows": table,
        "without_gates": ungated,
        "problems": shortened(problems, 3_000),
    }))
}

fn round(value: f64, digits: i32) -> f64 {
    let scale = 10f64.powi(digits);
    (value * scale).round() / scale
}

/// The run arguments of the compensation tools, with the method chosen by
/// the instrument when the caller did not say.
fn run_arguments(session: &Session, arguments: &mut Map<String, Value>) -> Result<RunArgs, AppError> {
    let controls = arguments
        .remove("controls")
        .ok_or_else(|| AppError::invalid("controls must list the control samples and their uses."))?;
    let first = controls
        .as_array()
        .and_then(|items| items.first())
        .and_then(|control| control.get("sample"))
        .and_then(Value::as_u64);
    let method = match arguments.remove("method") {
        Some(Value::Null) | None => match first {
            Some(sample) => json!(
                session
                    .comp_channels(&ChannelArgs {
                        samples: vec![sample]
                    })?
                    .method
            ),
            None => json!(Method::Compensation),
        },
        Some(method) => method,
    };
    let spectral = method.as_str() == Some("spectral");
    let run = json!({
        "controls": controls,
        "method": method,
        // Autofluorescence is taken out unless the caller says no. Only
        // spectral unmixing can do it.
        "autofluorescence": arguments
            .remove("autofluorescence")
            .and_then(|v| v.as_bool())
            .unwrap_or(spectral),
        "name": arguments.remove("name").unwrap_or(Value::Null),
    });
    Ok(serde_json::from_value(run)?)
}

/// What a preview says, without the spectra and the matrix's values: one
/// row per control with its quality figures, the autofluorescence found,
/// the matrix's size, and every note.
fn summary(preview: &Preview) -> Value {
    let detector = |at: Option<usize>| at.and_then(|at| preview.detectors.get(at).map(|d| d.name.clone()));
    // The controls with something to say come first, so that they are never
    // the ones a long list leaves out.
    let mut order: Vec<_> = preview.controls.iter().collect();
    order.sort_by_key(|control| control.problem.is_none() && control.notices.is_empty());
    let controls: Vec<Value> = order
        .into_iter()
        .map(|control| {
            let mut row = json!({
                "sample": control.sample,
                "name": control.name,
                "outcome": control.outcome,
                "events": control.events,
                "gated": control.gated,
            });
            let map = row.as_object_mut();
            if let Some(map) = map {
                let mut put = |key: &str, value: Value| {
                    if !value.is_null() {
                        map.insert(key.to_owned(), value);
                    }
                };
                put("stain", json!(control.stain));
                put("detector", json!(detector(control.detector)));
                if control.reference {
                    put("reference", json!(true));
                }
                put("positive", json!(control.positive));
                put("negative", json!(control.negative));
                put("stain_index", json!(control.separation.map(|v| round(v, 1))));
                put("grade", json!(control.grade));
                put("used", json!(control.used));
                put("problem", json!(control.problem));
                if !control.notices.is_empty() {
                    put("notices", json!(control.notices));
                }
            }
            row
        })
        .collect();
    let count = |outcome: &str| preview.controls.iter().filter(|c| c.outcome == outcome).count();
    let autofluorescence = preview.autofluorescence.as_ref().map(|found| {
        json!({
            "events": found.events,
            "explained": found.explained.map(|v| round(v, 4)),
            "signatures": found.signatures.iter().map(|signature| {
                let peak = signature
                    .signal
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.total_cmp(b.1))
                    .map(|(at, _)| at);
                json!({
                    "label": signature.label,
                    "events": signature.events,
                    "brightness": round(signature.brightness, 1),
                    "brightest_detector": detector(peak),
                })
            }).collect::<Vec<Value>>(),
        })
    });
    let matrix = preview.matrix.as_ref().map(|matrix| {
        json!({
            "name": matrix.name,
            "spectral": matrix.spectral,
            "detectors": matrix.detectors.len(),
            "outputs": matrix.outputs.iter().map(|output| json!({
                "name": output.name,
                "measures": output.label.clone().unwrap_or_else(|| output.detector.clone()),
            })).collect::<Vec<Value>>(),
        })
    });
    let separations: Vec<f64> = preview.controls.iter().filter_map(|c| c.separation).collect();
    json!({
        "method": preview.method,
        "built": preview.matrix.is_some(),
        "problem": preview.problem,
        "notes": preview.notes,
        "refused_for_wrong_color": preview.wrong_color,
        "quality": {
            "grade": preview.quality.as_ref().map(|quality| quality.grade.clone()),
            "stains_graded": preview.quality.as_ref().map(|quality| json!(quality.stains)),
            "samples_checked_for_unexplained_light": preview.quality.as_ref().and_then(|quality| quality.samples_checked),
            "unexplained_light": preview.quality.as_ref().and_then(|quality| quality.unexplained.as_ref()).map(|found| json!({
                "samples_with_it": found.samples.len(),
                "samples": shortened(found.samples.iter().map(|sample| json!(sample)).collect(), 2_000),
                "detectors": found.detectors,
                "share_of_light": found.share,
            })),
            "detectors_below_zero": preview.quality.as_ref().and_then(|quality| quality.reads_low.as_ref()).map(|found| json!({
                "samples_with_it": found.samples.len(),
                "of": found.looked_at,
                "samples": shortened(found.samples.iter().map(|sample| json!(sample)).collect(), 2_000),
                "detectors": found.detectors,
                "stains_too_low": found.stains,
            })),
            "unstained_events_checked": preview.quality.as_ref().and_then(|quality| quality.unstained_events),
            "controls": preview.controls.len(),
            "stains": count("stain"),
            "unstained": count("unstained"),
            "failed": count("failed"),
            "lowest_stain_index": separations.iter().copied().reduce(f64::min).map(|v| round(v, 1)),
            "controls_with_notices": preview.controls.iter().filter(|c| !c.notices.is_empty()).count(),
            "autofluorescence_explained": preview
                .autofluorescence
                .as_ref()
                .and_then(|found| found.explained)
                .map(|v| round(v, 4)),
        },
        "controls": shortened(controls, 12_000),
        "autofluorescence": autofluorescence,
        "matrix": matrix,
    })
}

/// The samples a step left out: how many, and the first ones with why.
fn left_out(samples: &[LeftOut]) -> Value {
    json!({
        "count": samples.len(),
        "samples": shortened(samples.iter().map(|sample| json!(sample)).collect(), 4_000),
    })
}

/// Holds a step back that would take gates away, naming them.
fn held(report: &CompReport) -> Result<(), AppError> {
    match &report.held {
        Some(gates) => Err(AppError::new(HELD, gates.text.clone())),
        None => Ok(()),
    }
}

/// `compensation_channels`.
pub fn channels(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let samples: Vec<u64> = pick(session, &mut arguments)?.iter().map(|row| row.id).collect();
    Ok(serde_json::to_value(
        session.comp_channels(&ChannelArgs { samples })?,
    )?)
}

/// `preview_compensation`: builds the matrix and stores nothing.
pub fn preview(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let run = run_arguments(session, &mut arguments)?;
    Ok(summary(&session.comp_run(&run)?))
}

/// `apply_compensation`: builds the matrix again from the same controls,
/// stores it and gives it to the picked samples, as one step of undo.
///
/// The matrix never passes through the model: an assistant that sent back
/// some two thousand values could change one, and the engine is the only
/// one that should decide them.
pub fn apply(session: &Session, mut arguments: Map<String, Value>, yes: bool) -> Result<Value, AppError> {
    let mut run = run_arguments(session, &mut arguments)?;
    let to: Vec<u64> = if picks(&arguments) {
        pick(session, &mut arguments)?.iter().map(|row| row.id).collect()
    } else {
        Vec::new()
    };
    run.samples.clone_from(&to);
    let preview = session.comp_run(&run)?;
    let Some(matrix) = preview.matrix.clone() else {
        return Err(AppError::invalid(format!(
            "No matrix was built, so nothing was stored. {}",
            preview.problem.clone().unwrap_or_default()
        )));
    };
    let report = session.comp_apply(ApplyArgs {
        matrix,
        samples: to,
        setup: Setup {
            controls: run.controls.clone(),
            autofluorescence: run.autofluorescence,
            quality: preview.quality.clone(),
        },
        hold: !yes,
    })?;
    held(&report)?;
    let mut built = summary(&preview);
    if let Some(map) = built.as_object_mut() {
        // The controls were shown by the preview; the reply keeps to what
        // the step did.
        map.remove("controls");
        map.remove("autofluorescence");
    }
    Ok(json!({
        "done": report.done,
        "label": report.label,
        "matrix": report.matrix,
        "assigned": report.assigned.len(),
        "left_out": left_out(&report.left_out),
        "built": built,
    }))
}

/// The proposed controls as a table.
fn proposed_rows(controls: &[Proposed]) -> Value {
    let rows: Vec<Value> = controls
        .iter()
        .map(|c| {
            json!([
                c.control.sample,
                c.well,
                c.name,
                c.control.usage,
                c.control.stain,
                c.control.detector,
                c.why
            ])
        })
        .collect();
    json!({
        "columns": ["sample", "well", "name", "use", "stain", "detector", "why"],
        "count": controls.len(),
        "rows": shortened(rows, 12_000),
    })
}

/// Controls taken from the plate map, by what each is for. A plate can have
/// a hundred of them, so the reply lists wells and ids, not rows.
fn proposed_groups(controls: &[Proposed]) -> Value {
    let mut groups: Vec<(Option<&str>, Vec<&Proposed>)> = Vec::new();
    for one in controls {
        let stain = one.control.stain.as_deref();
        match groups.iter_mut().find(|(known, _)| *known == stain) {
            Some((_, members)) => members.push(one),
            None => groups.push((stain, vec![one])),
        }
    }
    Value::Array(
        groups
            .into_iter()
            .map(|(stain, members)| {
                let mut says: BTreeMap<&str, usize> = BTreeMap::new();
                for one in &members {
                    *says.entry(one.says.as_deref().unwrap_or_default()).or_default() += 1;
                }
                let wells: Vec<&str> = members
                    .iter()
                    .filter(|one| !one.elsewhere)
                    .map(|one| one.well.as_deref().unwrap_or(&one.name))
                    .collect();
                json!({
                    "use": if stain.is_some() { "stain" } else { "unstained" },
                    "stain": stain,
                    "count": members.len(),
                    "map_says": says,
                    "wells": wells.join(" "),
                    "on_other_plates": members.iter().filter(|one| one.elsewhere).count(),
                    "samples": members.iter().map(|one| one.control.sample).collect::<Vec<u64>>(),
                })
            })
            .collect(),
    )
}

/// What the person said that texts of the plate map mean.
fn answers(arguments: &mut Map<String, Value>) -> Result<BTreeMap<String, String>, AppError> {
    match arguments.remove("stains") {
        Some(Value::Null) | None => Ok(BTreeMap::new()),
        Some(value) => serde_json::from_value(value).map_err(|_| {
            AppError::invalid(
                "stains must give each text of the plate map its meaning: {\"<text>\": \"unstained\", \"not a control\" or the stain's name}.",
            )
        }),
    }
}

/// `propose_controls`: which of a plate's samples FlowGo would take as
/// controls. Stores nothing.
pub fn propose(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let map = text_of(&arguments, "map").map(str::to_owned);
    arguments.remove("map");
    let mut flag = |key: &str| {
        arguments
            .remove(key)
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
    };
    let cells = flag("look_at_cells");
    let everywhere = flag("look_everywhere");
    let names = flag("from_names");
    let stains = answers(&mut arguments)?;
    let samples: Vec<u64> = pick(session, &mut arguments)?.iter().map(|row| row.id).collect();
    let beside = if cells && everywhere {
        pick(session, &mut Map::new())?.iter().map(|row| row.id).collect()
    } else {
        Vec::new()
    };
    let proposal = session.comp_propose(&ProposeArgs {
        samples,
        map,
        by: names.then_some(ProposeBy::Names),
        stains,
        cells,
        beside,
    })?;
    let mut reply = json!({
        "source": proposal.source,
        "map": proposal.map,
        "notes": proposal.notes,
        "control_maps": proposal.maps,
    });
    if proposal.source == "plate_map" {
        reply["controls"] = proposed_groups(&proposal.controls);
        reply["next"] = json!(
            "Show the person each group and ask whether these are the controls. Then call unmix_plate with from_plate_map: true, the same stains, and leave_out for samples they reject."
        );
        if !proposal.asked.is_empty() {
            reply["ask"] = json!(proposal.asked);
            reply["next"] = json!(
                "Ask the person what each text in ask means: unstained, one stain (which), or not a control. Do not guess. Call propose_controls again with the answers in stains, show the person each group and ask whether these are the controls. Then call unmix_plate with from_plate_map: true, the same stains, and leave_out for samples they reject."
            );
        }
    } else {
        reply["controls"] = proposed_rows(&proposal.controls);
    }
    Ok(reply)
}

/// `unmix_plate`: controls, matrix and the matrix given to the plate, as
/// one step of undo.
pub fn unmix(session: &Session, mut arguments: Map<String, Value>, yes: bool) -> Result<Value, AppError> {
    let controls: Vec<ControlSpec> = match arguments.remove("controls") {
        Some(Value::Null) | None => Vec::new(),
        Some(value) => serde_json::from_value(value)?,
    };
    let word = |arguments: &mut Map<String, Value>, key: &str| {
        arguments
            .remove(key)
            .and_then(|value| value.as_str().map(|text| text.trim().to_owned()))
            .filter(|text| !text.is_empty())
    };
    let map = word(&mut arguments, "map");
    let save_map = word(&mut arguments, "save_map");
    let name = word(&mut arguments, "name");
    let method: Option<Method> = match arguments.remove("method") {
        Some(Value::Null) | None => None,
        Some(value) => Some(serde_json::from_value(value)?),
    };
    let from_plate_map = arguments
        .remove("from_plate_map")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let stains = answers(&mut arguments)?;
    let leave_out: Vec<u64> = match arguments.remove("leave_out") {
        Some(Value::Null) | None => Vec::new(),
        Some(value) => serde_json::from_value(value)?,
    };
    let autofluorescence = arguments.remove("autofluorescence").and_then(|v| v.as_bool());
    if !picks(&arguments) {
        return Err(AppError::invalid(
            "Say which samples to unmix with samples, plate, group or name_contains.",
        ));
    }
    let samples: Vec<u64> = pick(session, &mut arguments)?.iter().map(|row| row.id).collect();
    if samples.is_empty() {
        return Err(AppError::invalid("No sample matches, so nothing was unmixed."));
    }
    let reply = session.comp_unmix(UnmixArgs {
        samples,
        controls,
        map,
        by: from_plate_map.then_some(ProposeBy::PlateMap),
        stains,
        leave_out,
        save_map,
        method,
        autofluorescence,
        name,
        hold: !yes,
    })?;
    held(&reply.report)?;
    let mut built = summary(&reply.preview);
    let mut notes = reply.notes.clone();
    if let Some(map) = built.as_object_mut() {
        // One list of notes, the proposal's first.
        if let Some(Value::Array(more)) = map.remove("notes") {
            notes.extend(
                more.into_iter()
                    .filter_map(|note| note.as_str().map(str::to_owned)),
            );
        }
    }
    let from = |why: &str| reply.controls.iter().filter(|c| c.why == why).count();
    Ok(json!({
        "done": reply.report.done,
        "label": reply.report.label,
        "matrix": reply.report.matrix,
        "assigned": reply.report.assigned.len(),
        "left_out": left_out(&reply.report.left_out),
        "saved_map": reply.saved_map,
        "controls_picked": from("Picked."),
        "controls_proposed": reply.controls.len() - from("Picked."),
        "notes": notes,
        "built": built,
    }))
}

/// `assign_compensation`: gives a stored matrix to the picked samples, or
/// takes theirs away.
pub fn assign(session: &Session, mut arguments: Map<String, Value>, yes: bool) -> Result<Value, AppError> {
    let matrix = match arguments.remove("matrix") {
        Some(Value::Null) | None => None,
        Some(value) => Some(
            value
                .as_u64()
                .ok_or_else(|| AppError::invalid("matrix must be a matrix id from list_compensation."))?,
        ),
    };
    if !picks(&arguments) {
        return Err(AppError::invalid(
            "Say which samples: samples, plate, group or name_contains.",
        ));
    }
    let samples = pick(session, &mut arguments)?.iter().map(|row| row.id).collect();
    let report = session.comp_assign(&AssignArgs {
        matrix,
        samples,
        hold: !yes,
    })?;
    held(&report)?;
    Ok(json!({
        "done": report.done,
        "label": report.label,
        "assigned": report.assigned.len(),
        "left_out": left_out(&report.left_out),
    }))
}

/// The matrices as `list_compensation` shows them: the samples of each as a
/// number, since a plate's worth of ids says little.
pub fn list_compensation(session: &Session) -> Result<Value, AppError> {
    Ok(Value::Array(
        session
            .comp_list()?
            .into_iter()
            .map(|row| {
                json!({
                    "id": row.id,
                    "name": row.name,
                    "spectral": row.spectral,
                    "outputs": row.outputs,
                    "detectors": row.detectors,
                    "samples": row.samples.len(),
                })
            })
            .collect(),
    ))
}

/// `show_plot`: the plot's picture and what it shows in words.
pub fn show_plot(session: &Session, arguments: Map<String, Value>) -> Result<(Value, Vec<u8>), AppError> {
    let arguments = serde_json::from_value(Value::Object(arguments))?;
    let frame = session.plot_picture(&arguments)?;
    Ok((frame.header, frame.data))
}

/// `create_group`, with the number of samples in the new group: a rule that
/// matches nothing would otherwise show only when a table comes out empty.
pub fn create_group(session: &Session, arguments: Map<String, Value>) -> Result<Value, AppError> {
    let report = session.create_group(serde_json::from_value(Value::Object(arguments))?)?;
    let made = session
        .groups()?
        .into_iter()
        .find(|group| report.ids.first() == Some(&group.id));
    let members = made.map_or(0, |group| group.members.len());
    let mut reply = json!({
        "done": report.done,
        "label": report.label,
        "group": report.ids.first(),
        "members": members,
    });
    if members == 0
        && let Some(map) = reply.as_object_mut()
    {
        map.insert(
            "note".to_owned(),
            json!("No sample is in this group. Check the rule: the file name is the keyword NAME, and $FIL is what the instrument wrote."),
        );
    }
    Ok(reply)
}

/// The text of an argument, for the callers in [`super::tools`].
pub fn label_of(arguments: &Map<String, Value>) -> Option<String> {
    text_of(arguments, "label").map(str::to_owned)
}
