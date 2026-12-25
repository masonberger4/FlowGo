//! `gate_positive`: percent positive against a control, for a whole plate.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use super::layouts::{parameter, population_path};
use super::plates::{shortened, text_of};
use super::steps::{conditions, innermost, paths, picked};
use crate::platemap::label_names;
use crate::positive::PositiveArgs;
use crate::{AppError, SampleRow, Session};

/// The population the gates go in when none is named: the innermost one, when
/// the samples have only one.
fn usual_population(session: &Session, rows: &[SampleRow]) -> Result<Vec<String>, AppError> {
    let mut found: BTreeSet<Vec<String>> = BTreeSet::new();
    for row in rows {
        let positive = session.positive_gates(&session.sampled(row.id)?)?;
        let all: Vec<Vec<String>> = paths(session, row.id)?
            .into_iter()
            .filter(|(id, _)| !positive.contains(id))
            .map(|(_, path)| path)
            .collect();
        found.extend(all.iter().filter(|path| innermost(path, &all)).cloned());
    }
    match found.len() {
        0 => Err(AppError::invalid(
            "These samples have no gates yet. Gate them first with auto_gate_samples.",
        )),
        1 => Ok(found.pop_first().unwrap_or_default()),
        _ => Err(AppError::invalid(format!(
            "Say with population which one the positive cells are counted in: {}.",
            found
                .iter()
                .take(12)
                .map(|path| path.join("/"))
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// `gate_positive`.
pub fn gate(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    let rows = picked(session, &mut arguments)?;
    let column = text_of(&arguments, "control_column")
        .unwrap_or_default()
        .to_owned();
    if column.is_empty() || text_of(&arguments, "control").is_none() {
        return Err(AppError::invalid(
            "Say with control_column and control which wells are the control, such as Stain and the isotype. Ask the person; do not guess it.",
        ));
    }
    // What a control shares with its samples: all else the plate map says,
    // unless the caller says what.
    let within: Vec<String> = match arguments.get("within") {
        None | Some(Value::Null) => label_names(rows.iter().flat_map(|row| row.labels.keys()))
            .into_iter()
            .filter(|name| name.to_lowercase() != column.trim().to_lowercase())
            .collect(),
        Some(within) => serde_json::from_value(within.clone())?,
    };
    let by: Vec<&String> = std::iter::once(&column).chain(&within).collect();
    arguments.insert("by".to_owned(), json!(by));
    arguments.remove("within");
    let conditions = conditions(&rows, &mut arguments)?;
    let path = match text_of(&arguments, "population") {
        Some(asked) => population_path(session, &rows, asked)?,
        None => usual_population(session, &rows)?,
    };
    let parameters = match arguments.get("stains") {
        None | Some(Value::Null) => None,
        Some(Value::String(one)) => Some(vec![parameter(session, &rows, one)?]),
        Some(several) => {
            let names: Vec<String> = serde_json::from_value(several.clone())?;
            let found: Result<Vec<String>, AppError> =
                names.iter().map(|name| parameter(session, &rows, name)).collect();
            Some(found?)
        }
    };
    let report = session.auto_positive(&PositiveArgs {
        samples: Some(rows.iter().map(|row| row.id).collect()),
        conditions,
        path: Some(path.clone()),
        parameters,
        percentile: arguments.get("percentile").and_then(Value::as_f64),
        leave_out_tail: arguments
            .get("leave_out_tail")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        ..PositiveArgs::default()
    })?;
    // The doubtful controls first, for the list may be cut.
    let mut controls = report.controls;
    controls.sort_by_key(|control| control.reason.is_none());
    let doubtful = controls.iter().filter(|control| control.reason.is_some()).count();
    Ok(json!({
        "done": report.report.done,
        "label": report.report.label,
        "gated": report.gated,
        "gates_added": report.added,
        "gates_moved": report.moved,
        "inside": path.join("/"),
        "populations": report.populations.iter().map(|path| path.join("/")).collect::<Vec<_>>(),
        "begins_at_percentile_of_control": report.percentile,
        "same_in_control": within,
        "doubtful_controls": doubtful,
        "controls": shortened(controls.iter().map(|control| json!(control)).collect(), 6_000),
        "skipped": {
            "count": report.skipped.len(),
            "samples": shortened(report.skipped.iter().map(|sample| json!(sample)).collect(), 3_000),
        },
        "notes": report.notes,
        "next": "results_table puts the percentages beside the medians. Report both: a percentage says nothing of how bright the cells are, and against a doubtful control it can read too low.",
    }))
}
