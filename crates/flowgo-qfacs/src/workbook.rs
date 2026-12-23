//! Reads a qFACS setup workbook (the template of `qfacs/schema.py`) into a [`Setup`].
//!
//! A port of `qfacs/setup_io.py`. The Experiment sheet holds label and value pairs in its
//! first two columns; every other sheet is a table whose headers sit on row 4 and whose
//! records start on row 5. Columns are found by their header text, so their order and any
//! columns FlowGo does not use do not matter. A cell that cannot be read becomes an error
//! [`Issue`] naming its sheet and workbook row, and the record keeps a blank in its place.

use std::path::Path;

use calamine::{Data, Reader, open_workbook_auto};

use crate::setup::{BeadRun, CellLine, Experiment, Issue, LayoutLine, Level, Plate, ROWS, Reagent, Setup};

/// Workbook row (counted from 1) of the table headers.
pub(crate) const HEADER_ROW: u32 = 4;
/// Workbook row (counted from 1) of the first record.
const FIRST_DATA_ROW: u32 = 5;

/// The sheets of the template, in its order.
const SHEETS: [&str; 6] = [
    "Experiment",
    "Beads",
    "Reagents",
    "Cell_Lines",
    "Plates",
    "Layout",
];

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Text,
    Number,
    Int,
    YesNo,
    Row,
}

/// A column FlowGo reads: its key, its header texts (the current one first) and its kind.
pub(crate) struct Field {
    pub(crate) key: &'static str,
    pub(crate) headers: &'static [&'static str],
    pub(crate) kind: Kind,
    pub(crate) required: bool,
}

const fn f(key: &'static str, headers: &'static [&'static str], kind: Kind, required: bool) -> Field {
    Field {
        key,
        headers,
        kind,
        required,
    }
}

use Kind::{Int, Number, Row, Text, YesNo};

pub(crate) const EXPERIMENT: &[Field] = &[
    f("experiment_id", &["Experiment ID"], Text, true),
    f(
        "pe_parameter",
        &["PE parameter (as in the data, e.g. PE-A or B5 (575)-A)"],
        Text,
        false,
    ),
    f(
        "live_gate",
        &["Live gate name (last gate of the path)"],
        Text,
        false,
    ),
    f(
        "fixed_after_staining",
        &["Cells fixed after staining? (Y/N)"],
        YesNo,
        false,
    ),
    f("min_live_events", &["Min live events per well (QC)"], Int, false),
    f("bead_r2_min", &["Bead curve R² minimum (QC)"], Number, false),
    f(
        "saturation_k",
        &["Saturated when top conc ≥ k × Kd (k)"],
        Number,
        false,
    ),
];

pub(crate) const BEADS: &[Field] = &[
    f("bead_run", &["Bead run ID"], Text, true),
    f("kit_lot", &["Kit lot #"], Text, true),
    f("pe_low", &["PE/bead Low"], Number, true),
    f("pe_med_low", &["PE/bead Med-Low"], Number, true),
    f("pe_med_high", &["PE/bead Med-High"], Number, true),
    f("pe_high", &["PE/bead High"], Number, true),
];

pub(crate) const REAGENTS: &[Field] = &[
    f("name", &["Name (used in Layout)"], Text, true),
    f("target", &["Target antigen"], Text, false),
    f("is_isotype", &["Isotype control? (Y/N)"], YesNo, true),
    f("host", &["Host species"], Text, false),
    f("isotype", &["Isotype / Fc"], Text, false),
    f("clone", &["Clone"], Text, false),
    f("catalog", &["Catalog #"], Text, false),
    f("lot", &["Lot #"], Text, false),
    f("fp_ratio", &["F/P (PE per antibody)"], Number, false),
    f(
        "valency",
        &["Valency (antigens per antibody bound)"],
        Number,
        false,
    ),
    f("mw_kda", &["MW (kDa)"], Number, false),
    f("matched_isotype", &["Matched isotype (Name)"], Text, false),
];

pub(crate) const CELL_LINES: &[Field] = &[
    f("cell_line", &["Cell line"], Text, true),
    f("source_id", &["Source / internal ID"], Text, false),
];

pub(crate) const PLATES: &[Field] = &[
    f("plate_id", &["Plate ID"], Text, true),
    f("bead_run", &["Bead run ID"], Text, true),
];

pub(crate) const LAYOUT: &[Field] = &[
    f("plate_id", &["Plate ID"], Text, true),
    f("row", &["Row (A-H)"], Row, true),
    f("cell_line", &["Cell line"], Text, true),
    f("reagent", &["Reagent (Name)"], Text, true),
    f("top_conc_ug_ml", &["Top conc, final (µg/mL)"], Number, true),
    f("dilution_factor", &["Dilution factor"], Number, true),
    f("first_col", &["First column"], Int, true),
    f("n_points", &["Number of points"], Int, true),
    f("blank_cols", &["No-antibody column(s)"], Text, false),
];

/// A read cell.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Text(String),
    Number(f64),
    Yes(bool),
}

/// One record: the value of each key, where the cell was filled and readable.
#[derive(Default)]
struct Record {
    row: u32,
    values: Vec<(&'static str, Value)>,
}

impl Record {
    fn get(&self, key: &str) -> Option<&Value> {
        self.values.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    fn text(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::Text(s)) => s.clone(),
            Some(Value::Number(n)) => number_text(*n),
            Some(Value::Yes(y)) => if *y { "Y" } else { "N" }.to_owned(),
            None => String::new(),
        }
    }

    fn number(&self, key: &str) -> Option<f64> {
        match self.get(key) {
            Some(Value::Number(n)) => Some(*n),
            _ => None,
        }
    }

    fn yes(&self, key: &str) -> bool {
        matches!(self.get(key), Some(Value::Yes(true)))
    }
}

/// A whole number without its ".0", as Python's reader turns 12.0 into "12".
fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// A header as the reader compares it: without a trailing " *", trimmed, in lower case.
fn norm_header(text: &str) -> String {
    text.replace(" *", "").trim().to_lowercase()
}

fn cell_text(cell: Option<&Data>) -> String {
    match cell {
        Some(Data::String(s)) => s.clone(),
        Some(Data::Float(n)) => number_text(*n),
        Some(Data::Int(n)) => n.to_string(),
        Some(Data::Bool(b)) => b.to_string(),
        Some(Data::DateTimeIso(s) | Data::DurationIso(s)) => s.clone(),
        Some(Data::DateTime(d)) => number_text(d.as_f64()),
        _ => String::new(),
    }
}

fn is_blank(cell: Option<&Data>) -> bool {
    match cell {
        None | Some(Data::Empty) => true,
        Some(Data::String(s)) => s.trim().is_empty(),
        _ => false,
    }
}

/// Reads one cell as the field's kind: nothing for a blank, or why it cannot be read.
fn convert(field: &Field, cell: Option<&Data>) -> Result<Option<Value>, String> {
    if is_blank(cell) {
        return Ok(None);
    }
    let header = field.headers[0];
    match field.kind {
        Kind::Number | Kind::Int => {
            let n = match cell {
                Some(Data::Float(n)) => *n,
                Some(Data::Int(n)) => *n as f64,
                Some(Data::String(s)) => s
                    .trim()
                    .replace(',', "")
                    .parse::<f64>()
                    .map_err(|_| format!("'{header}' must be a number, got '{}'", s.trim()))?,
                _ => return Err(format!("'{header}' must be a number")),
            };
            if field.kind == Kind::Int && n.fract() != 0.0 {
                return Err(format!("'{header}' must be a whole number, got {n}"));
            }
            Ok(Some(Value::Number(n)))
        }
        Kind::YesNo => {
            let text = cell_text(cell).trim().to_uppercase();
            match text.as_str() {
                "Y" | "YES" | "TRUE" => Ok(Some(Value::Yes(true))),
                "N" | "NO" | "FALSE" => Ok(Some(Value::Yes(false))),
                _ => Err(format!(
                    "'{header}' must be Y or N, got '{}'",
                    cell_text(cell).trim()
                )),
            }
        }
        Kind::Row => {
            let text = cell_text(cell).trim().to_uppercase();
            if text.len() == 1 && ROWS.contains(text.as_str()) {
                Ok(Some(Value::Text(text)))
            } else {
                Err(format!(
                    "'{header}' must be a row letter A-H, got '{}'",
                    cell_text(cell).trim()
                ))
            }
        }
        Kind::Text => Ok(Some(Value::Text(cell_text(cell).trim().to_owned()))),
    }
}

fn error(sheet: &str, row: Option<u32>, message: String) -> Issue {
    let message = match row {
        Some(row) => format!("row {row}: {message}"),
        None => message,
    };
    Issue::new(Level::Error, sheet, None, message)
}

/// The label and value pairs of the Experiment sheet.
fn read_kv(range: &calamine::Range<Data>, sheet: &str, fields: &[Field], issues: &mut Vec<Issue>) -> Record {
    let mut record = Record::default();
    let rows = range.end().map_or(0, |(r, _)| r + 1);
    for r in 0..rows {
        let label = norm_header(&cell_text(range.get_value((r, 0))));
        let Some(field) = fields
            .iter()
            .find(|f| f.headers.iter().any(|h| norm_header(h) == label))
        else {
            continue;
        };
        match convert(field, range.get_value((r, 1))) {
            Ok(Some(value)) => record.values.push((field.key, value)),
            Ok(None) => {}
            Err(message) => issues.push(error(sheet, Some(r + 1), message)),
        }
    }
    record
}

/// The records of a table sheet.
fn read_table(
    range: &calamine::Range<Data>,
    sheet: &str,
    fields: &[Field],
    issues: &mut Vec<Issue>,
) -> Vec<Record> {
    let Some((end_row, end_col)) = range.end() else {
        for field in fields.iter().filter(|f| f.required) {
            issues.push(error(
                sheet,
                Some(HEADER_ROW),
                format!("required column '{}' not found", field.headers[0]),
            ));
        }
        return Vec::new();
    };
    let mut columns: Vec<(&Field, u32)> = Vec::new();
    for c in 0..=end_col {
        let header = norm_header(&cell_text(range.get_value((HEADER_ROW - 1, c))));
        if header.is_empty() {
            continue;
        }
        if let Some(field) = fields
            .iter()
            .find(|f| f.headers.iter().any(|h| norm_header(h) == header))
            && !columns.iter().any(|(f, _)| f.key == field.key)
        {
            columns.push((field, c));
        }
    }
    for field in fields {
        if field.required && !columns.iter().any(|(f, _)| f.key == field.key) {
            issues.push(error(
                sheet,
                Some(HEADER_ROW),
                format!("required column '{}' not found", field.headers[0]),
            ));
        }
    }
    let mut records = Vec::new();
    for r in (FIRST_DATA_ROW - 1)..=end_row {
        if columns.iter().all(|(_, c)| is_blank(range.get_value((r, *c)))) {
            continue;
        }
        let mut record = Record {
            row: r + 1,
            values: Vec::new(),
        };
        for (field, c) in &columns {
            match convert(field, range.get_value((r, *c))) {
                Ok(Some(value)) => record.values.push((field.key, value)),
                Ok(None) => {}
                Err(message) => issues.push(error(sheet, Some(r + 1), message)),
            }
        }
        records.push(record);
    }
    records
}

/// `"12"` → `[12]`; `"11, 12"` or `"11;12"` → `[11, 12]`; blank → `[]`.
pub fn parse_cols(text: &str) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for part in text.replace(';', ",").split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let n: f64 = part.parse().map_err(|_| part.to_owned())?;
        if n.fract() != 0.0 || !(0.0..=u32::MAX as f64).contains(&n) {
            return Err(part.to_owned());
        }
        out.push(n as u32);
    }
    Ok(out)
}

/// Reads a setup workbook. The issues hold unreadable cells and missing sheets or columns;
/// [`crate::validate`] checks the setup itself.
pub fn read_setup(path: &Path) -> Result<(Setup, Vec<Issue>), String> {
    let mut workbook =
        open_workbook_auto(path).map_err(|e| format!("cannot read the setup workbook: {e}"))?;
    let names = workbook.sheet_names();
    let mut setup = Setup::default();
    let mut issues = Vec::new();
    for sheet in SHEETS {
        if !names.iter().any(|n| n == sheet) {
            issues.push(error(
                sheet,
                None,
                "sheet is missing (start from the qFACS template)".to_owned(),
            ));
            continue;
        }
        let range = workbook
            .worksheet_range(sheet)
            .map_err(|e| format!("cannot read sheet {sheet}: {e}"))?;
        match sheet {
            "Experiment" => setup.experiment = experiment(&read_kv(&range, sheet, EXPERIMENT, &mut issues)),
            "Beads" => {
                setup.beads = read_table(&range, sheet, BEADS, &mut issues)
                    .iter()
                    .map(|r| BeadRun {
                        bead_run: r.text("bead_run"),
                        kit_lot: r.text("kit_lot"),
                        pe: ["pe_low", "pe_med_low", "pe_med_high", "pe_high"]
                            .map(|k| r.number(k).unwrap_or(0.0)),
                    })
                    .collect();
            }
            "Reagents" => {
                setup.reagents = read_table(&range, sheet, REAGENTS, &mut issues)
                    .iter()
                    .map(|r| Reagent {
                        name: r.text("name"),
                        target: r.text("target"),
                        is_isotype: r.yes("is_isotype"),
                        host: r.text("host"),
                        isotype: r.text("isotype"),
                        fp_ratio: r.number("fp_ratio"),
                        valency: r.number("valency"),
                        mw_kda: r.number("mw_kda"),
                        matched_isotype: Some(r.text("matched_isotype")).filter(|s| !s.is_empty()),
                        clone: r.text("clone"),
                        catalog: r.text("catalog"),
                        lot: r.text("lot"),
                    })
                    .collect();
            }
            "Cell_Lines" => {
                setup.cell_lines = read_table(&range, sheet, CELL_LINES, &mut issues)
                    .iter()
                    .map(|r| CellLine {
                        cell_line: r.text("cell_line"),
                        source_id: r.text("source_id"),
                    })
                    .collect();
            }
            "Plates" => {
                setup.plates = read_table(&range, sheet, PLATES, &mut issues)
                    .iter()
                    .map(|r| Plate {
                        plate_id: r.text("plate_id"),
                        bead_run: r.text("bead_run"),
                    })
                    .collect();
            }
            _ => {
                for r in read_table(&range, sheet, LAYOUT, &mut issues) {
                    let blank_text = r.text("blank_cols");
                    let blank_cols = parse_cols(&blank_text).unwrap_or_else(|_| {
                        issues.push(error(
                            sheet,
                            Some(r.row),
                            format!(
                                "no-antibody column(s) '{blank_text}' must be column numbers like 12 or 11,12"
                            ),
                        ));
                        Vec::new()
                    });
                    setup.layout.push(LayoutLine {
                        plate_id: r.text("plate_id"),
                        row: r.text("row"),
                        cell_line: r.text("cell_line"),
                        reagent: r.text("reagent"),
                        top_conc_ug_ml: r.number("top_conc_ug_ml").unwrap_or(0.0),
                        dilution_factor: r.number("dilution_factor").unwrap_or(0.0),
                        first_col: r.number("first_col").map_or(0, |n| n.max(0.0) as u32),
                        n_points: r.number("n_points").map_or(0, |n| n.max(0.0) as u32),
                        blank_cols,
                    });
                }
            }
        }
    }
    Ok((setup, issues))
}

fn experiment(r: &Record) -> Experiment {
    Experiment {
        experiment_id: r.text("experiment_id"),
        pe_parameter: r.text("pe_parameter"),
        live_gate: r.text("live_gate"),
        min_live_events: r.number("min_live_events"),
        bead_r2_min: r.number("bead_r2_min"),
        saturation_k: r.number("saturation_k"),
        fixed_after_staining: r.yes("fixed_after_staining"),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_cols;

    #[test]
    fn blank_columns_are_read_like_python() {
        assert_eq!(parse_cols(""), Ok(vec![]));
        assert_eq!(parse_cols("12"), Ok(vec![12]));
        assert_eq!(parse_cols("11, 12"), Ok(vec![11, 12]));
        assert_eq!(parse_cols("11;12"), Ok(vec![11, 12]));
        assert_eq!(parse_cols("12.0"), Ok(vec![12]));
        assert!(parse_cols("1.5").is_err());
        assert!(parse_cols("x").is_err());
    }
}
