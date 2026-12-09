//! The one error type of the table engine and its exporters.

use std::fmt;

use flowgo_gate::GateError;

/// Everything that can go wrong while computing or exporting a table.
///
/// Nothing in this crate panics on bad input. A sample that lacks a
/// population or a parameter is not an error: its cell is left empty.
#[derive(Debug)]
#[non_exhaustive]
pub enum TableError {
    /// The gating engine could not evaluate a sample or compute a statistic.
    Gate(GateError),
    /// The export file could not be written.
    Io(std::io::Error),
    /// The Excel file could not be built, with the reason: more rows or
    /// columns than a sheet holds, or a cell text longer than Excel allows.
    Xlsx(String),
    /// A row was added with a different number of values than the table has
    /// visible columns.
    WrongColumnCount {
        /// Visible columns in the table.
        expected: usize,
        /// Values in the row.
        found: usize,
    },
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TableError::Gate(error) => write!(f, "the sample could not be gated: {error}"),
            TableError::Io(error) => write!(f, "the export file could not be written: {error}"),
            TableError::Xlsx(reason) => write!(f, "the Excel file could not be built: {reason}"),
            TableError::WrongColumnCount { expected, found } => {
                write!(
                    f,
                    "the table has {expected} columns and the row has {found} values"
                )
            }
        }
    }
}

impl std::error::Error for TableError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            TableError::Gate(error) => Some(error),
            TableError::Io(error) => Some(error),
            TableError::Xlsx(_) | TableError::WrongColumnCount { .. } => None,
        }
    }
}

impl From<GateError> for TableError {
    fn from(error: GateError) -> TableError {
        TableError::Gate(error)
    }
}

impl From<std::io::Error> for TableError {
    fn from(error: std::io::Error) -> TableError {
        TableError::Io(error)
    }
}
