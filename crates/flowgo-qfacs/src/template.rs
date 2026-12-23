//! Writes a blank qFACS setup workbook: the sheets and headers [`crate::read_setup`] reads,
//! with nothing filled in, for a person to fill in and import.
//!
//! The headers come from the reader's own field tables, so the two cannot drift apart.
//! Rows 1 to 3 of every sheet (title, what the sheet is for, a hint per column) are not read.

use std::path::Path;

use rust_xlsxwriter::{DataValidation, Format, Workbook, Worksheet, XlsxError};

use crate::analysis::{DEFAULT_BEAD_R2_MIN, DEFAULT_MIN_EVENTS, DEFAULT_SATURATION_K};
use crate::setup::ROWS;
use crate::workbook::{BEADS, CELL_LINES, EXPERIMENT, Field, HEADER_ROW, Kind, LAYOUT, PLATES, REAGENTS};

/// The last row (counted from 0) that carries the Y/N and row letter lists.
const LAST_LIST_ROW: u32 = 499;

/// The table sheets in the template's order: name, columns and what the sheet is for.
const TABLES: [(&str, &[Field], &str); 5] = [
    (
        "Beads",
        BEADS,
        "One line per Quantibrite PE bead tube. The PE molecules per bead are on the kit lot's flyer.",
    ),
    (
        "Reagents",
        REAGENTS,
        "One line per PE antibody and per isotype control.",
    ),
    ("Cell_Lines", CELL_LINES, "One line per cell line."),
    (
        "Plates",
        PLATES,
        "One line per plate, with the bead tube that was read with it.",
    ),
    (
        "Layout",
        LAYOUT,
        "One line per titration: one cell line and one reagent, diluted along one row of a plate.",
    ),
];

/// What to type in a column or an Experiment value.
fn hint(sheet: &str, key: &str) -> String {
    let text = match (sheet, key) {
        ("Experiment", "experiment_id") => "A name for the experiment; it heads the results.",
        ("Experiment", "pe_parameter" | "live_gate") => "Can also be chosen in FlowGo after the import.",
        ("Experiment", "fixed_after_staining") => "Y or N. Noted on the results' Summary.",
        ("Experiment", "min_live_events") => {
            return format!("Blank = {DEFAULT_MIN_EVENTS}. Wells with fewer live events are flagged.");
        }
        ("Experiment", "bead_r2_min") => return format!("Blank = {DEFAULT_BEAD_R2_MIN}."),
        ("Experiment", "saturation_k") => return format!("Blank = {DEFAULT_SATURATION_K}."),
        ("Beads", "bead_run") => "Any short name, e.g. B1",
        ("Beads", "kit_lot") => "From the kit",
        ("Beads", _) => "PE molecules per bead",
        ("Reagents", "name") => "Short and unique",
        ("Reagents", "is_isotype") => "Y or N",
        ("Reagents", "fp_ratio") => "Blank = 1, flagged",
        ("Reagents", "valency") => "Blank = 1",
        ("Reagents", "mw_kda") => "Blank = 150",
        ("Reagents", "matched_isotype") => "An isotype's Name",
        ("Plates", "plate_id") => "Any short name, e.g. P1",
        ("Plates" | "Layout", "bead_run" | "plate_id" | "cell_line" | "reagent") => "As named on its sheet",
        ("Layout", "row") => "A to H",
        ("Layout", "top_conc_ug_ml") => "In the first column",
        ("Layout", "dilution_factor") => "e.g. 3 for 1:3 steps",
        ("Layout", "first_col") => "1 to 12",
        ("Layout", "n_points") => "Wells, left to right",
        ("Layout", "blank_cols") => "e.g. 12 or 11,12",
        _ => "",
    };
    text.to_owned()
}

/// The header of a field as the template shows it: required ones carry " *".
fn header(field: &Field) -> String {
    let name = field.headers.first().copied().unwrap_or_default();
    if field.required {
        format!("{name} *")
    } else {
        name.to_owned()
    }
}

/// The list a cell of this kind is picked from, if it has one.
fn list(kind: Kind) -> Result<Option<DataValidation>, XlsxError> {
    let choices: Vec<String> = match kind {
        Kind::YesNo => vec!["Y".to_owned(), "N".to_owned()],
        Kind::Row => ROWS.chars().map(String::from).collect(),
        _ => return Ok(None),
    };
    Ok(Some(DataValidation::new().allow_list_strings(&choices)?))
}

/// Writes a blank setup workbook, which reads back as an empty setup with nothing unreadable.
pub fn write_blank_setup(path: &Path) -> Result<(), XlsxError> {
    let title = Format::new().set_bold().set_font_size(14);
    let grey = Format::new().set_italic().set_font_color("808080");
    let bold = Format::new().set_bold();
    let head = Format::new().set_bold().set_background_color("DDEBF7");
    let mut wb = Workbook::new();

    let mut ws = Worksheet::new();
    ws.set_name("Experiment")?;
    ws.write_string_with_format(0, 0, "qFACS setup: Experiment", &title)?;
    ws.write_string_with_format(
        1,
        0,
        "Fill in column B, then the other sheets. * = required. Import the saved workbook on FlowGo's qFACS screen.",
        &grey,
    )?;
    for (i, field) in EXPERIMENT.iter().enumerate() {
        let row = 2 + i as u32;
        ws.write_string_with_format(row, 0, header(field), &bold)?;
        ws.write_string_with_format(row, 2, hint("Experiment", field.key), &grey)?;
        if let Some(choices) = list(field.kind)? {
            ws.add_data_validation(row, 1, row, 1, &choices)?;
        }
    }
    ws.set_column_width(0, 52)?;
    ws.set_column_width(1, 24)?;
    ws.set_column_width(2, 60)?;
    wb.push_worksheet(ws);

    for (name, fields, note) in TABLES {
        let mut ws = Worksheet::new();
        ws.set_name(name)?;
        ws.write_string_with_format(0, 0, format!("qFACS setup: {name}"), &title)?;
        ws.write_string_with_format(1, 0, format!("{note} * = required."), &grey)?;
        for (j, field) in fields.iter().enumerate() {
            let col = j as u16;
            let (text, tip) = (header(field), hint(name, field.key));
            let width = text.chars().count().max(tip.chars().count()) + 3;
            ws.set_column_width(col, width.clamp(14, 44) as f64)?;
            ws.write_string_with_format(HEADER_ROW - 2, col, tip, &grey)?;
            ws.write_string_with_format(HEADER_ROW - 1, col, text, &head)?;
            if let Some(choices) = list(field.kind)? {
                ws.add_data_validation(HEADER_ROW, col, LAST_LIST_ROW, col, &choices)?;
            }
        }
        ws.set_freeze_panes(HEADER_ROW, 0)?;
        wb.push_worksheet(ws);
    }
    wb.save(path)
}
