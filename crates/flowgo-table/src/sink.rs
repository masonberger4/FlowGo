//! Where the rows of a table go.

use crate::error::TableError;
use crate::format::Cell;

/// Receives a table one row at a time.
///
/// The first row is the header and the first cell of every row is its
/// label. A sink writes each row out as it arrives and keeps none of them.
pub trait TableSink {
    /// Takes the next row.
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError>;

    /// Completes the output. Until this returns, an export file does not
    /// exist under its final name.
    fn finish(&mut self) -> Result<(), TableError>;
}

/// A table held in memory, for showing on screen and for tests. Unlike the
/// file sinks it keeps every row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MemoryTable {
    /// The rows so far, header first.
    pub rows: Vec<Vec<Cell>>,
}

impl TableSink for MemoryTable {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        self.rows.push(cells.to_vec());
        Ok(())
    }

    fn finish(&mut self) -> Result<(), TableError> {
        Ok(())
    }
}
