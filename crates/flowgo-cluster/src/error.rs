//! Errors of the clustering engine.

use std::fmt;

/// Why a clustering call failed.
#[derive(Debug, Clone, PartialEq)]
pub enum ClusterError {
    /// No parameters were given.
    NoColumns,
    /// The columns have different lengths.
    UnevenColumns {
        /// Length of the first column.
        expected: usize,
        /// Index of the column that differs.
        column: usize,
        /// Its length.
        found: usize,
    },
    /// The data has fewer events than the map has nodes.
    TooFewEvents {
        /// Events given.
        events: usize,
        /// Nodes asked for.
        nodes: usize,
    },
    /// A value is NaN or infinite.
    NotFinite {
        /// Column of the value.
        column: usize,
        /// Event index of the value.
        event: usize,
    },
    /// An option is out of range.
    BadOption(&'static str),
    /// The data to map has another number of parameters than the map.
    DimensionMismatch {
        /// Parameters of the map.
        expected: usize,
        /// Parameters given.
        found: usize,
    },
    /// The job was cancelled.
    Cancelled,
}

impl fmt::Display for ClusterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoColumns => write!(f, "no parameters were chosen for clustering"),
            Self::UnevenColumns {
                expected,
                column,
                found,
            } => {
                write!(
                    f,
                    "parameter {column} has {found} events, the first has {expected}"
                )
            }
            Self::TooFewEvents { events, nodes } => {
                write!(f, "{events} events are too few for a map of {nodes} nodes")
            }
            Self::NotFinite { column, event } => {
                write!(
                    f,
                    "event {event} has a value that is not a finite number in parameter {column}"
                )
            }
            Self::BadOption(what) => write!(f, "invalid option: {what}"),
            Self::DimensionMismatch { expected, found } => {
                write!(
                    f,
                    "the map was trained on {expected} parameters, {found} were given"
                )
            }
            Self::Cancelled => write!(f, "clustering was cancelled"),
        }
    }
}

impl std::error::Error for ClusterError {}
