//! The tools that set up, check, run, read and export a qFACS analysis.
//!
//! The analysis is the qFACS screen's own (`crate::qfacs`): the same stored
//! setup, gates and calculation, so an agent and the screen give the same
//! numbers. A run made here is kept apart from the screen's last run, so
//! that a number on the screen still opens to its own math.
//!
//! What a person would see on the screen before pressing Run (wells with no
//! sample, samples with no live gate) is checked here and said in words,
//! because a model that only gets empty wells back cannot tell why.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, PoisonError};

use flowgo_qfacs::{Issue, Level, expand_wells, validate};
use serde_json::{Map, Value, json};

use super::plates::{ROOM, fitting, page, pick, picks, shortened, text_of};
use crate::qfacs::{FileArgs, LastRun, QfacsConfig, SetArgs, find_population, plate_well, population_paths};
use crate::{AppError, SampleRow, Session};

/// Rows of a page of fits or wells.
const PAGE: usize = 100;

const NO_SETUP: &str = "The workspace has no qFACS setup yet. Ask the person for their filled-in setup workbook and give its path to import_qfacs_setup, or write them an empty one with qfacs_blank_workbook.";

/// `value` to four significant figures, enough to report and short to read.
/// The workbook and the math have them all.
fn short(value: f64) -> Value {
    if value == 0.0 || !value.is_finite() {
        return json!(value);
    }
    format!("{value:.3e}")
        .parse::<f64>()
        .map_or(Value::Null, |v| json!(v))
}

fn short_or_none(value: Option<f64>) -> Value {
    value.map_or(Value::Null, short)
}

fn interval(value: Option<(f64, f64)>) -> Value {
    value.map_or(Value::Null, |(low, high)| json!([short(low), short(high)]))
}

/// The workbook's path, which must be a `.xlsx` or have no extension.
fn workbook(arguments: &Map<String, Value>) -> Result<FileArgs, AppError> {
    let path = text_of(arguments, "path")
        .ok_or_else(|| AppError::invalid("Give the workbook's full path as path."))?;
    let excel = Path::new(path)
        .extension()
        .is_none_or(|e| e.eq_ignore_ascii_case("xlsx"));
    if !excel {
        return Err(AppError::invalid(
            "FlowGo writes this as an Excel workbook: end the path in .xlsx.",
        ));
    }
    Ok(FileArgs {
        path: path.to_owned(),
    })
}

/// `qfacs_blank_workbook`.
pub fn blank(session: &Session, arguments: &Map<String, Value>) -> Result<Value, AppError> {
    let written = session.qfacs_template(&workbook(arguments)?)?;
    Ok(json!({
        "path": written.path,
        "next": "The person fills it in: every sheet has a hint under each heading. Then import it with import_qfacs_setup.",
    }))
}

/// `import_qfacs_setup`: stores the workbook's setup and checks it.
pub fn import(session: &Session, arguments: &Map<String, Value>) -> Result<Value, AppError> {
    let path = text_of(arguments, "path")
        .ok_or_else(|| AppError::invalid("Give the workbook's full path as path."))?;
    let view = session.qfacs_import(&FileArgs {
        path: path.to_owned(),
    })?;
    let mut reply = checked(session, &view.config, &view.issues)?;
    reply["done"] = json!(view.done);
    reply["label"] = json!(view.label);
    Ok(reply)
}

/// `check_qfacs`.
pub fn check(session: &Session) -> Result<Value, AppError> {
    let config = session
        .qfacs_config()?
        .ok_or_else(|| AppError::invalid(NO_SETUP))?;
    checked(session, &config, &validate(&config.setup))
}

/// The entry of `list` that `arguments` names by `key`, or the only one.
fn entry<'a, T>(
    list: &'a mut [T],
    name: impl Fn(&T) -> &str,
    arguments: &Map<String, Value>,
    key: &str,
) -> Result<&'a mut T, AppError> {
    let wanted = text_of(arguments, key);
    let at = match wanted {
        None if list.len() == 1 => Some(0),
        None => None,
        Some(wanted) => list.iter().position(|item| name(item) == wanted),
    };
    let known = list.iter().map(&name).collect::<Vec<_>>().join(", ");
    at.and_then(|at| list.get_mut(at))
        .ok_or_else(|| AppError::invalid(format!("Give {key} as one of the setup's: {known}.")))
}

/// The objects of a list argument.
fn objects(arguments: &Map<String, Value>, key: &str) -> Result<Vec<Map<String, Value>>, AppError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(value) => value
            .as_array()
            .and_then(|items| items.iter().map(|item| item.as_object().cloned()).collect())
            .ok_or_else(|| AppError::invalid(format!("{key} must be a list of objects."))),
    }
}

/// `choose_qfacs_samples`: which samples, gates and parameter the stored
/// setup measures. What is left out stays as it was.
pub fn choose(session: &Session, arguments: &Map<String, Value>) -> Result<Value, AppError> {
    let mut config = session
        .qfacs_config()?
        .ok_or_else(|| AppError::invalid(NO_SETUP))?;
    if let Some(name) = text_of(arguments, "pe_parameter") {
        config.setup.experiment.pe_parameter = name.to_owned();
    }
    if let Some(name) = text_of(arguments, "live_gate") {
        config.setup.experiment.live_gate = name.to_owned();
    }
    for mut wanted in objects(arguments, "plates")? {
        if !picks(&wanted) {
            return Err(AppError::invalid(
                "Say which samples each plate has: samples, plate, group or name_contains.",
            ));
        }
        let plate = entry(&mut config.plates, |p| &p.plate_id, &wanted, "plate_id")?;
        let samples: Vec<u64> = pick(session, &mut wanted)?.iter().map(|row| row.id).collect();
        if samples.is_empty() {
            return Err(AppError::invalid(format!(
                "No sample matches for plate {}. list_samples shows the names and plates there are.",
                plate.plate_id
            )));
        }
        plate.samples = samples;
    }
    for wanted in objects(arguments, "beads")? {
        let source = entry(&mut config.beads, |b| &b.bead_run, &wanted, "bead_run")?;
        if let Some(sample) = wanted.get("sample").filter(|v| !v.is_null()) {
            let id = sample
                .as_u64()
                .ok_or_else(|| AppError::invalid("sample must be a sample id from list_samples."))?;
            session.sampled(id)?;
            source.sample = Some(id);
        }
        if let Some(gates) = wanted.get("gates").filter(|v| !v.is_null()) {
            source.gates = serde_json::from_value(gates.clone()).map_err(|_| {
                AppError::invalid("gates must be the names of the four bead gates, Low to High.")
            })?;
        }
    }
    let view = session.qfacs_set(SetArgs {
        config,
        label: Some("Choose qFACS samples".to_owned()),
    })?;
    let mut reply = checked(session, &view.config, &view.issues)?;
    reply["done"] = json!(view.done);
    reply["label"] = json!(view.label);
    Ok(reply)
}

/// `gate_bead_peaks`: the four bead gates, placed from the events. When
/// FlowGo is not sure of the peaks it places none, and the error says why.
pub fn gate_beads(session: &Session, arguments: Map<String, Value>) -> Result<Value, AppError> {
    let done = session.auto_beads(&serde_json::from_value(Value::Object(arguments))?)?;
    let gates: Vec<Value> = done
        .gates
        .iter()
        .map(|gate| {
            json!({
                "name": gate.name, "events": gate.events, "peak": short(gate.peak),
                "from": short(gate.from), "to": short(gate.to), "gmfi": short_or_none(gate.gmfi),
            })
        })
        .collect();
    Ok(json!({
        "done": done.report.done,
        "label": done.report.label,
        "sample": done.sample,
        "name": done.name,
        "parameter": done.parameter,
        "inside": { "population": done.inside, "placed_now": done.inside_placed, "events": done.events },
        "gates": gates,
        "bead_run": done.bead_run,
        "bead_line": done.line.map(|line| json!({
            "check": line.qc, "r2": short(line.r2), "slope": short(line.slope),
            "recovery_percent": line.recovery.map(|r| (100.0 * r).round()),
        })),
        "to_check": done.review,
    }))
}

/// What a run of `config` would find, and what is in its way.
fn checked(session: &Session, config: &QfacsConfig, issues: &[Issue]) -> Result<Value, AppError> {
    let setup = &config.setup;
    let pe = setup.experiment.pe_parameter.trim();
    let live = setup.experiment.live_gate.trim();
    let all = session.samples()?;
    let (mut to_fix, mut to_know) = (Vec::new(), Vec::new());
    for issue in issues {
        let said = format!("{}: {}", issue.section, issue.message);
        match issue.level {
            Level::Error => to_fix.push(said),
            Level::Warning => to_know.push(said),
        }
    }
    if live.is_empty() {
        to_fix.push("The setup names no live gate.".to_owned());
    }
    // Samples that could tell the person what the names should have been.
    let (mut no_gate, mut no_parameter) = (Vec::new(), Vec::new());
    let mut calculated = false;
    let mut parameter = |id: u64| -> Result<bool, AppError> {
        let found = session.parameter_rows(id)?.into_iter().find(|row| row.name == pe);
        calculated |= found.as_ref().is_some_and(|row| row.calculated);
        Ok(found.is_some())
    };

    let mut bead_ids = BTreeSet::new();
    let mut no_beads = false;
    let mut beads = Vec::new();
    for source in &config.beads {
        let run = &source.bead_run;
        let Some(id) = session.qfacs_bead_sample(source, &all) else {
            to_fix.push(format!(
                "Bead run {run}: no sample has all four bead gates ({}). gate_bead_peaks places them.",
                source.gates.join(", ")
            ));
            beads.push(json!({ "bead_run": run, "sample": null }));
            no_beads = true;
            continue;
        };
        bead_ids.insert(id);
        let sample = match session.sampled(id) {
            Ok(sample) => sample,
            Err(e) => {
                to_fix.push(format!("Bead run {run}: {}", e.message));
                continue;
            }
        };
        for gate in &source.gates {
            if let Err(e) = find_population(&sample, gate) {
                to_fix.push(format!("Bead run {run}: {}", e.message));
                no_gate.push(id);
            }
        }
        for mark in session.auto_marks(id)?.iter().filter(|mark| !mark.changed) {
            to_know.push(format!(
                "Bead run {run}: the automatic gate {} is worth a look. {}",
                mark.gate, mark.reason
            ));
        }
        if !parameter(id)? {
            to_fix.push(format!("Bead run {run}: its sample has no parameter named {pe}."));
            no_parameter.push(id);
        }
        beads.push(json!({
            "bead_run": run, "sample": id, "name": sample.record.name,
            "chosen_by": if source.sample.is_some() { "setup" } else { "first sample with the four gates" },
            "gates": source.gates,
        }));
    }

    let (layout, _) = expand_wells(setup);
    let mut plates = Vec::new();
    let mut no_samples = false;
    for plate in &config.plates {
        let name = &plate.plate_id;
        let ids = session.qfacs_plate_samples(plate, config.plates.len() == 1, &all, &bead_ids);
        let mut waiting: BTreeSet<&str> = layout
            .iter()
            .filter(|w| w.plate_id == *name)
            .map(|w| w.well.as_str())
            .collect();
        let wells = waiting.len();
        let (mut twice, mut unplaced, mut outside) = (Vec::new(), 0, 0);
        let (mut ungated, mut unread, mut missing) = (Vec::new(), Vec::new(), Vec::new());
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for id in &ids {
            let Ok(sample) = session.sampled(*id) else {
                missing.push(json!(id));
                continue;
            };
            let Some(well) = plate_well(&sample) else {
                unplaced += 1;
                continue;
            };
            if seen.contains(&well) {
                twice.push(json!(well));
                continue;
            }
            if !waiting.remove(well.as_str()) {
                outside += 1;
                continue;
            }
            if !live.is_empty() && find_population(&sample, live).is_err() {
                ungated.push(json!(well));
                no_gate.push(*id);
            }
            if !parameter(*id)? {
                unread.push(json!(well));
                no_parameter.push(*id);
            }
            seen.insert(well);
        }
        let found = seen.len();
        if ids.is_empty() {
            no_samples = true;
            to_fix.push(format!(
                "Plate {name}: no samples. No sample's plate keyword is {name}, so choose them with choose_qfacs_samples."
            ));
        } else if found == 0 && wells > 0 {
            to_fix.push(format!(
                "Plate {name}: none of its {} samples is a well of the layout.",
                ids.len()
            ));
        }
        for (list, what) in [
            (&ungated, format!("have no single population {live}")),
            (&unread, format!("have no parameter {pe}")),
        ] {
            if list.is_empty() {
                continue;
            }
            let said = format!("Plate {name}: {} of {found} wells {what}.", list.len());
            if list.len() == found {
                to_fix.push(said);
            } else {
                to_know.push(format!("{said} They will have no value."));
            }
        }
        if !waiting.is_empty() && found > 0 {
            to_know.push(format!(
                "Plate {name}: {} of the layout's {wells} wells have no sample.",
                waiting.len()
            ));
        }
        if !twice.is_empty() {
            to_know.push(format!(
                "Plate {name}: {} samples are a well that another sample already is, and are left out. Two plates may be mixed: choose this plate's samples.",
                twice.len()
            ));
        }
        plates.push(json!({
            "plate_id": name,
            "samples": ids.len(),
            "chosen_by": if plate.samples.is_empty() { "FlowGo" } else { "setup" },
            "wells_in_layout": wells,
            "wells_found": found,
            "wells_without_sample": shortened(waiting.iter().map(|w| json!(w)).collect(), 600),
            "wells_without_live_gate": shortened(ungated, 600),
            "wells_without_parameter": shortened(unread, 600),
            "wells_twice": shortened(twice, 600),
            "samples_not_in_layout": outside,
            "samples_without_well": unplaced,
            "samples_not_readable": shortened(missing, 600),
        }));
    }
    if calculated {
        to_know.push(format!(
            "{pe} is a compensated, unmixed or derived value, not a detector's own. The beads calibrate the detector, so ask the person whether that is meant."
        ));
    }

    let mut reply = json!({
        "ready": to_fix.is_empty(),
        "to_fix": shortened(to_fix.into_iter().map(Value::from).collect(), 4_000),
        "to_know": shortened(to_know.into_iter().map(Value::from).collect(), 4_000),
        "experiment": setup.experiment.experiment_id,
        "workbook": config.source,
        "pe_parameter": pe,
        "live_gate": live,
        "cell_lines": setup.cell_lines.len(),
        "reagents": setup.reagents.len(),
        "beads": beads,
        "plates": shortened(plates, 8_000),
    });
    if no_samples {
        let mut names: BTreeMap<&str, u64> = BTreeMap::new();
        for row in &all {
            *names.entry(row.plate.as_deref().unwrap_or("")).or_default() += 1;
        }
        reply["plate_keywords_there_are"] = shortened(
            names
                .into_iter()
                .map(|(plate, samples)| json!({ "plate": plate, "samples": samples }))
                .collect(),
            2_000,
        );
    }
    if no_beads {
        reply["bead_samples_there_may_be"] = may_be_beads(session, &all)?;
    }
    if let Some(id) = no_gate.first() {
        let mut paths = BTreeSet::new();
        population_paths(&session.sampled(*id)?, &mut paths);
        reply["populations_there_are"] = json!({
            "sample": id,
            "paths": shortened(paths.into_iter().map(Value::from).collect(), 2_000),
        });
    }
    if let Some(id) = no_parameter.first() {
        let rows = session.parameter_rows(*id)?;
        let near = |text: &str| text.to_uppercase().contains("PE");
        let mut names: Vec<_> = rows
            .iter()
            .filter(|row| near(&row.name) || row.label.as_deref().is_some_and(near))
            .collect();
        if names.is_empty() {
            names = rows.iter().collect();
        }
        reply["parameters_there_are"] = json!({
            "sample": id,
            "parameters": shortened(
                names.iter().map(|row| json!({ "name": row.name, "label": row.label })).collect(),
                2_000,
            ),
        });
    }
    Ok(reply)
}

/// The samples that could be the bead tube, by a name with "bead" in it or
/// by having no well, and their populations.
fn may_be_beads(session: &Session, all: &[SampleRow]) -> Result<Value, AppError> {
    let mut found = Vec::new();
    for row in all {
        let Ok(sample) = session.sampled(row.id) else {
            continue;
        };
        if row.name.to_lowercase().contains("bead") || plate_well(&sample).is_none() {
            let mut paths = BTreeSet::new();
            population_paths(&sample, &mut paths);
            let paths = shortened(paths.into_iter().map(Value::from).collect(), 500);
            found.push(json!({ "sample": row.id, "name": row.name, "populations": paths }));
        }
    }
    Ok(shortened(found, 3_000))
}

/// The assistant's last run of the open workspace.
fn last(session: &Session) -> Result<Arc<LastRun>, AppError> {
    session
        .assistant_qfacs
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .ok_or_else(|| AppError::invalid("Call run_qfacs first."))
}

fn keep(session: &Session, run: LastRun) -> Arc<LastRun> {
    let run = Arc::new(run);
    *session
        .assistant_qfacs
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(run.clone());
    run
}

/// `run_qfacs`: runs the analysis and gives the bead curves, the first page
/// of fits and what was flagged.
pub fn run(session: &Session) -> Result<Value, AppError> {
    if session.qfacs_config()?.is_none() {
        return Err(AppError::invalid(NO_SETUP));
    }
    let run = keep(session, session.qfacs_measure()?);
    let results = &run.reply.results;
    let said = |level: Level| -> Vec<Value> {
        results
            .issues
            .iter()
            .filter(|issue| issue.level == level)
            .map(|issue| json!(format!("{}: {}", issue.section, issue.message)))
            .collect()
    };
    // The same flag on many wells is one line, without its own number:
    // "low events (53 < 1000)" and "low events (71 < 1000)" are one.
    let mut flagged: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for well in &results.wells {
        for flag in &well.flags {
            let kind = if flag.starts_with("low events") {
                "low events"
            } else {
                flag
            };
            flagged
                .entry(kind)
                .or_default()
                .push(json!(format!("{} {}", well.well.plate_id, well.well.well)));
        }
    }
    let flagged = flagged
        .into_iter()
        .map(|(flag, wells)| json!({ "flag": flag, "count": wells.len(), "wells": shortened(wells, 300) }))
        .collect();
    let beads: Vec<Value> = results
        .beads
        .iter()
        .map(|curve| {
            json!({
                "bead_run": curve.bead_run,
                "sample": run.reply.bead_samples.get(&curve.bead_run),
                "slope": short(curve.slope),
                "r2": curve.r2,
                "recovery": curve.recovery.map(short),
                "check": curve.qc,
            })
        })
        .collect();
    Ok(json!({
        "calculated": !results.fits.is_empty(),
        "errors": shortened(said(Level::Error), 2_000),
        "warnings": shortened(said(Level::Warning), 1_500),
        "problems": shortened(run.reply.problems.iter().map(|p| json!(p)).collect(), 2_000),
        "beads": shortened(beads, 1_500),
        "wells": results.wells.len(),
        "flagged_wells": shortened(flagged, 3_500),
        "limits": {
            "min_live_events": results.settings.min_live_events,
            "bead_r2_min": results.settings.bead_r2_min,
            "saturation_k": results.settings.saturation_k,
        },
        "fits": fits(&run, &Map::new(), 9_000),
        "next": "More fits, or the wells: qfacs_results. The math of a number: show_qfacs_math. The workbook: export_qfacs.",
    }))
}

/// Whether `value` is what the argument `key` asks for, if it asks.
fn asked(arguments: &Map<String, Value>, key: &str, value: &str) -> bool {
    text_of(arguments, key).is_none_or(|wanted| wanted.eq_ignore_ascii_case(value))
}

/// One page of `rows` that fits in `room`, as a table.
fn table(rows: Vec<Value>, columns: Value, arguments: &Map<String, Value>, room: usize) -> Value {
    let total = rows.len();
    let (mut rows, offset) = page(rows, arguments, PAGE);
    fitting(&mut rows, room);
    let end = offset + rows.len();
    json!({
        "total": total,
        "offset": offset,
        "next_offset": (end < total).then_some(end),
        "columns": columns,
        "rows": rows,
    })
}

fn fits(run: &LastRun, arguments: &Map<String, Value>, room: usize) -> Value {
    let flagged = arguments.get("flagged").and_then(Value::as_bool).unwrap_or(false);
    let rows = run
        .reply
        .results
        .fits
        .iter()
        .filter(|row| asked(arguments, "cell_line", &row.cell_line))
        .filter(|row| asked(arguments, "reagent", &row.reagent))
        .filter(|row| text_of(arguments, "plate").is_none_or(|p| row.plates.iter().any(|q| q == p)))
        .filter(|row| !flagged || !row.flags.is_empty())
        .map(|row| {
            json!([
                row.cell_line,
                row.reagent,
                row.model,
                row.status(),
                short_or_none(row.antigens),
                short_or_none(row.fit.bmax),
                interval(row.fit.bmax_ci),
                short_or_none(row.fit.kd),
                interval(row.fit.kd_ci),
                short_or_none(row.kd_nm),
                short_or_none(row.fit.r2),
                row.fit.n,
                row.saturation,
                row.flags,
            ])
        })
        .collect();
    let columns = json!([
        "cell_line",
        "reagent",
        "model",
        "status",
        "antigens_per_cell",
        "bmax",
        "bmax_95",
        "kd_ug_ml",
        "kd_95",
        "kd_nM",
        "r2",
        "points",
        "saturation",
        "flags"
    ]);
    table(rows, columns, arguments, room)
}

fn wells(run: &LastRun, arguments: &Map<String, Value>) -> Value {
    let flagged = arguments.get("flagged").and_then(Value::as_bool).unwrap_or(false);
    let rows = run
        .reply
        .results
        .wells
        .iter()
        .filter(|row| asked(arguments, "plate", &row.well.plate_id))
        .filter(|row| asked(arguments, "cell_line", &row.well.cell_line))
        .filter(|row| {
            text_of(arguments, "reagent").is_none() || {
                let name = row.well.reagent.as_deref().unwrap_or("");
                asked(arguments, "reagent", name)
            }
        })
        .filter(|row| !flagged || !row.flags.is_empty())
        .map(|row| {
            json!([
                row.well.plate_id,
                row.well.well,
                row.well.cell_line,
                row.well.reagent,
                short(row.well.conc_ug_ml),
                row.count,
                short_or_none(row.gmfi),
                short_or_none(row.pe),
                short_or_none(row.net_pe),
                short_or_none(row.abc),
                short_or_none(row.iso_abc),
                short_or_none(row.specific),
                row.flags,
            ])
        })
        .collect();
    let columns = json!([
        "plate",
        "well",
        "cell_line",
        "reagent",
        "ug_ml",
        "live_events",
        "gmfi",
        "pe_per_cell",
        "net_pe",
        "abc",
        "isotype_abc",
        "specific_abc",
        "flags"
    ]);
    table(rows, columns, arguments, ROOM)
}

/// `qfacs_results`: a page of the fits or the wells of the last run.
pub fn results(session: &Session, arguments: &Map<String, Value>) -> Result<Value, AppError> {
    let run = last(session)?;
    let mut reply = match text_of(arguments, "show").unwrap_or("fits") {
        "fits" => fits(&run, arguments, ROOM),
        "wells" => wells(&run, arguments),
        _ => return Err(AppError::invalid("show is fits or wells.")),
    };
    let now = session.lock().as_ref().map(|open| open.file.revision());
    if now != Some(run.revision) {
        reply["note"] = json!(
            "The workspace has changed since this run. Call run_qfacs again if gates, samples or the setup changed."
        );
    }
    Ok(reply)
}

/// `show_qfacs_math`.
pub fn math(session: &Session, arguments: Map<String, Value>) -> Result<Value, AppError> {
    let run = last(session)?;
    let wanted = serde_json::from_value(Value::Object(arguments)).map_err(|e| {
        AppError::invalid(format!(
            "{e}. A bead number needs bead_run; a well number plate and well; a fit number cell_line, reagent and model."
        ))
    })?;
    Ok(serde_json::to_value(session.qfacs_math_of(&run, &wanted)?)?)
}

/// `export_qfacs`: measures again and writes the workbook, and says so when
/// its numbers are not those of the run the agent has read.
pub fn export(session: &Session, arguments: &Map<String, Value>) -> Result<Value, AppError> {
    let target = workbook(arguments)?;
    if session.qfacs_config()?.is_none() {
        return Err(AppError::invalid(NO_SETUP));
    }
    let before = last(session).ok();
    let run = session.qfacs_measure()?;
    let errors: Vec<Value> = run
        .reply
        .results
        .issues
        .iter()
        .filter(|issue| issue.level == Level::Error)
        .map(|issue| json!(format!("{}: {}", issue.section, issue.message)))
        .collect();
    let written = session.qfacs_write(&run, &target)?;
    let same = before.map(|before| before.reply.results == run.reply.results);
    keep(session, run);
    let mut reply = json!({
        "path": written.path,
        "fits": written.fits,
        "wells": written.wells,
        "errors": shortened(errors, 2_000),
        "problems": shortened(written.problems.into_iter().map(Value::from).collect(), 2_000),
        "same_numbers_as_last_run": same,
    });
    if same == Some(false) {
        reply["note"] = json!(
            "The gates, samples or setup changed since run_qfacs, so the workbook has other numbers than you read. Read them again with qfacs_results before you report any."
        );
    }
    Ok(reply)
}
