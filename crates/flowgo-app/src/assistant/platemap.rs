//! The tools for plate maps: what each well holds, from a file or from text
//! the person gave.

use serde_json::{Map, Value, json};

use super::plates::{ROOM, fitting, page, pick, picks};
use crate::platemap::{PlateMapArgs, WriteList};
use crate::{AppError, Session};

/// The rows of a preview, unless the caller asks for fewer or more.
const PAGE: usize = 100;

/// Turns the picking arguments into sample ids. With none of them the map
/// is for every sample.
fn picked(session: &Session, arguments: &mut Map<String, Value>) -> Result<(), AppError> {
    if picks(arguments) {
        let ids: Vec<u64> = pick(session, arguments)?.iter().map(|row| row.id).collect();
        if ids.is_empty() {
            return Err(AppError::invalid(
                "No sample matches. list_samples shows the names and plates there are.",
            ));
        }
        arguments.insert("samples".to_owned(), json!(ids));
    }
    Ok(())
}

/// `read_plate_map`: the preview, with its rows in pages.
pub fn read(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    picked(session, &mut arguments)?;
    let paging = arguments.clone();
    let args: PlateMapArgs = serde_json::from_value(Value::Object(arguments))?;
    let preview = session.read_plate_map(&args)?;
    let total = preview.rows.len();
    let mut columns = vec!["id", "well", "plate"];
    columns.extend(preview.columns.iter().filter(|c| c.used).map(|c| c.name.as_str()));
    let (rows, offset) = page(preview.rows.iter().collect(), &paging, PAGE);
    let mut rows: Vec<Value> = rows
        .iter()
        .map(|row| {
            let mut cells = vec![json!(row.sample), json!(row.well), json!(row.plate)];
            cells.extend(row.values.iter().map(|value| json!(value)));
            Value::Array(cells)
        })
        .collect();
    let mut reply = json!({
        "ready": preview.problems.is_empty(),
        "problems": preview.problems,
        "notes": preview.notes,
        "sheet": preview.sheet,
        "sheets": preview.sheets,
        "map_columns": preview.columns,
        "samples": preview.samples,
        "matched": total,
        "changes": preview.changes,
        "offset": offset,
        "columns": columns,
    });
    fitting(&mut rows, ROOM.saturating_sub(reply.to_string().len()));
    let end = offset + rows.len();
    reply["next_offset"] = json!((end < total).then_some(end));
    reply["rows"] = Value::Array(rows);
    Ok(reply)
}

/// `apply_plate_map`.
pub fn apply(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    picked(session, &mut arguments)?;
    let args: PlateMapArgs = serde_json::from_value(Value::Object(arguments))?;
    let report = session.apply_plate_map(&args)?;
    Ok(json!({
        "done": report.step.done,
        "label": report.step.label,
        "columns": report.columns,
        "matched": report.matched,
        "changes": report.changes,
        "notes": report.notes,
    }))
}

/// `write_plate_list`.
pub fn write(session: &Session, mut arguments: Map<String, Value>) -> Result<Value, AppError> {
    picked(session, &mut arguments)?;
    let args: WriteList = serde_json::from_value(Value::Object(arguments))?;
    Ok(json!(session.write_plate_list(&args)?))
}
