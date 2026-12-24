//! The Excel exporter.
//!
//! The workbook has the look of the one FlowJo exports: a single sheet
//! named `Sheet0`, Arial 10, every cell in the General format, numbers as
//! numeric cells and everything else as text. FlowJo writes the older
//! `.xls` format. This writes `.xlsx`, which every Excel since 2007 opens.
//!
//! Rows are not kept in memory. Each one goes to a temporary file in the
//! export's folder as it arrives, and the workbook is assembled from that
//! file at the end.

use std::path::Path;

use rust_xlsxwriter::{Format, Workbook, Worksheet, XlsxError};

use crate::error::TableError;
use crate::file::PendingFile;
use crate::format::Cell;
use crate::sink::TableSink;

/// Excel's row height and column width, in pixels, for a workbook whose
/// default font is Arial 10.
const ARIAL_10_ROW: u32 = 17;
const ARIAL_10_COLUMN: u32 = 64;

/// Writes a table to an Excel `.xlsx` file.
///
/// The file is written under a temporary name and takes its real name when
/// the export finishes, so a failed export never leaves half a workbook
/// behind or damages an older export. A sheet holds 1,048,576 rows and
/// 16,384 columns, and a table that needs more is an error.
pub struct XlsxFile {
    workbook: Workbook,
    row: u32,
    /// The sheet added last: its place, name, header and next row.
    side: Option<Side>,
    pending: PendingFile,
    finished: bool,
}

/// A sheet after the table's own, such as the math behind it.
struct Side {
    index: usize,
    name: String,
    /// How many sheets its rows have needed.
    parts: usize,
    header: Vec<Cell>,
    widths: Vec<f64>,
    row: u32,
    /// Rows one sheet holds.
    holds: u32,
}

/// Rows an Excel sheet holds.
const SHEET_ROWS: u32 = 1_048_576;

impl XlsxFile {
    /// Starts an Excel export to `path`.
    pub fn create(path: impl AsRef<Path>) -> Result<XlsxFile, TableError> {
        let pending = PendingFile::new(path.as_ref());
        let mut workbook = Workbook::new();
        // Each call fails cleanly if the folder cannot be written to. The
        // first covers the system's temporary folder, which every new sheet
        // touches, and the second moves the row file next to the export.
        workbook.set_tempdir(std::env::temp_dir())?;
        workbook.set_tempdir(pending.folder())?;
        let font = Format::new().set_font_name("Arial").set_font_size(10);
        workbook.set_default_format(&font, ARIAL_10_ROW, ARIAL_10_COLUMN)?;
        workbook.add_worksheet_with_constant_memory().set_name("Sheet0")?;
        Ok(XlsxFile {
            workbook,
            row: 0,
            side: None,
            pending,
            finished: false,
        })
    }

    /// Sets the widths of the table's columns, in characters. Call it before
    /// the first row.
    pub fn set_widths(&mut self, widths: &[f64]) -> Result<(), TableError> {
        let sheet = self.workbook.worksheet_from_index(0)?;
        for (column, width) in (0_u16..).zip(widths) {
            sheet.set_column_width(column, *width)?;
        }
        Ok(())
    }

    /// Adds a sheet after the table's: a header that stays in view and can
    /// filter the rows, and a width per column, in characters.
    /// [`write_sheet_row`](XlsxFile::write_sheet_row) fills it. Rows past
    /// what a sheet holds go on in another one, such as `Math 2`.
    pub fn add_sheet(&mut self, name: &str, columns: &[(&str, f64)]) -> Result<(), TableError> {
        self.end_sheet()?;
        self.start_sheet(Side {
            index: 0,
            name: name.to_owned(),
            parts: 0,
            header: columns
                .iter()
                .map(|(name, _)| Cell::Text((*name).to_owned()))
                .collect(),
            widths: columns.iter().map(|(_, width)| *width).collect(),
            row: 0,
            holds: SHEET_ROWS,
        })
    }

    /// Writes the next row of the sheet added last.
    pub fn write_sheet_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        if self.side.as_ref().is_some_and(|side| side.row >= side.holds) {
            self.end_sheet()?;
            if let Some(side) = self.side.take() {
                self.start_sheet(side)?;
            }
        }
        let Some(side) = &mut self.side else {
            return Err(TableError::Xlsx("the export has no sheet for this row".into()));
        };
        write_cells(self.workbook.worksheet_from_index(side.index)?, side.row, cells)?;
        side.row += 1;
        Ok(())
    }

    fn start_sheet(&mut self, mut side: Side) -> Result<(), TableError> {
        side.index = self.workbook.worksheets().len();
        side.parts += 1;
        side.row = 1;
        let name = if side.parts == 1 {
            side.name.clone()
        } else {
            format!("{} {}", side.name, side.parts)
        };
        let sheet = self.workbook.add_worksheet_with_constant_memory();
        sheet.set_name(name)?;
        sheet.set_freeze_panes(1, 0)?;
        for (column, width) in (0_u16..).zip(&side.widths) {
            sheet.set_column_width(column, *width)?;
        }
        write_cells(sheet, 0, &side.header)?;
        self.side = Some(side);
        Ok(())
    }

    /// Lets the header of the sheet added last filter its rows.
    fn end_sheet(&mut self) -> Result<(), TableError> {
        if let Some(side) = &self.side
            && let Some(last) = u16::try_from(side.header.len())
                .ok()
                .and_then(|n| n.checked_sub(1))
        {
            let sheet = self.workbook.worksheet_from_index(side.index)?;
            sheet.autofilter(0, 0, side.row - 1, last)?;
        }
        Ok(())
    }
}

impl TableSink for XlsxFile {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        let sheet = self.workbook.worksheet_from_index(0)?;
        write_cells(sheet, self.row, cells)?;
        self.row = self.row.checked_add(1).ok_or_else(too_large)?;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), TableError> {
        if self.finished {
            return Err(TableError::Xlsx("the export is already finished".into()));
        }
        self.end_sheet()?;
        self.workbook.save(self.pending.partial())?;
        self.pending.commit()?;
        self.finished = true;
        Ok(())
    }
}

fn write_cells(sheet: &mut Worksheet, row: u32, cells: &[Cell]) -> Result<(), TableError> {
    for (column, cell) in cells.iter().enumerate() {
        let column = u16::try_from(column).map_err(|_| too_large())?;
        match cell {
            Cell::Empty => {}
            Cell::Text(text) if text.is_empty() => {}
            Cell::Text(text) => {
                sheet.write_string(row, column, text)?;
            }
            Cell::Number { value, .. } => {
                sheet.write_number(row, column, *value)?;
            }
        }
    }
    Ok(())
}

fn too_large() -> TableError {
    TableError::Xlsx("the table has more rows or columns than an Excel sheet holds".into())
}

impl From<XlsxError> for TableError {
    fn from(error: XlsxError) -> TableError {
        match error {
            XlsxError::IoError(error) => TableError::Io(error),
            other => TableError::Xlsx(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use calamine::{Reader, Xlsx, open_workbook};

    use super::*;

    #[test]
    fn a_full_sheet_goes_on_in_another() {
        let path = std::env::temp_dir().join(format!("flowgo-sheets-{}.xlsx", std::process::id()));
        let mut file = XlsxFile::create(&path).unwrap();
        file.add_sheet("Math", &[("Row", 10.0)]).unwrap();
        file.side.as_mut().unwrap().holds = 3;
        for row in 1..=5 {
            let cell = Cell::Number {
                value: f64::from(row),
                text: row.to_string(),
            };
            file.write_sheet_row(&[cell]).unwrap();
            // The table's own rows come in between.
            file.write_row(&[Cell::Text(format!("Sample {row}"))]).unwrap();
        }
        file.finish().unwrap();

        let mut book: Xlsx<_> = open_workbook(&path).unwrap();
        assert_eq!(book.sheet_names(), ["Sheet0", "Math", "Math 2", "Math 3"]);
        let column = |book: &mut Xlsx<_>, name: &str| -> Vec<String> {
            let sheet = book.worksheet_range(name).unwrap();
            sheet.rows().map(|row| row[0].to_string()).collect()
        };
        assert_eq!(column(&mut book, "Sheet0").len(), 5);
        assert_eq!(column(&mut book, "Math"), ["Row", "1", "2"]);
        assert_eq!(column(&mut book, "Math 2"), ["Row", "3", "4"]);
        assert_eq!(column(&mut book, "Math 3"), ["Row", "5"]);
        // The Windows CI machine can hold a new workbook for a moment.
        let _ = std::fs::remove_file(&path);
    }
}
