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

use rust_xlsxwriter::{Format, Workbook, XlsxError};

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
    pending: PendingFile,
    finished: bool,
}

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
            pending,
            finished: false,
        })
    }
}

impl TableSink for XlsxFile {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        let sheet = self.workbook.worksheet_from_index(0)?;
        for (column, cell) in cells.iter().enumerate() {
            let column = u16::try_from(column).map_err(|_| too_large())?;
            match cell {
                Cell::Empty => {}
                Cell::Text(text) if text.is_empty() => {}
                Cell::Text(text) => {
                    sheet.write_string(self.row, column, text)?;
                }
                Cell::Number { value, .. } => {
                    sheet.write_number(self.row, column, *value)?;
                }
            }
        }
        self.row = self.row.checked_add(1).ok_or_else(too_large)?;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), TableError> {
        if self.finished {
            return Err(TableError::Xlsx("the export is already finished".into()));
        }
        self.workbook.save(self.pending.partial())?;
        self.pending.commit()?;
        self.finished = true;
        Ok(())
    }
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
