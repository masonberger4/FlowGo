//! The one error type of this crate.

use std::fmt;

use flowgo_cache::{BudgetError, CacheError};
use flowgo_comp::CompError;
use flowgo_gate::GateError;
use flowgo_journal::JournalError;

/// Everything that can go wrong between the gating engine and the event
/// cache.
#[derive(Debug)]
#[non_exhaustive]
pub enum AnalysisError {
    /// The gating engine refused something.
    Gate(GateError),
    /// A compensation or unmixing matrix could not be used.
    Comp(CompError),
    /// The event cache or the memory budget refused something.
    Cache(CacheError),
    /// The workspace file refused something.
    Journal(JournalError),
    /// An object in the workspace file could not be read.
    Stored {
        /// The kind of the object, such as `population`.
        kind: String,
        /// The id of the object.
        id: String,
        /// What is wrong with it.
        why: String,
    },
    /// A request that does not hold together, with the reason.
    Invalid(String),
}

impl fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnalysisError::Gate(e) => e.fmt(f),
            AnalysisError::Comp(e) => e.fmt(f),
            AnalysisError::Cache(e) => e.fmt(f),
            AnalysisError::Journal(e) => e.fmt(f),
            AnalysisError::Stored { kind, id, why } => {
                write!(f, "the workspace's {kind} {id:?} cannot be read: {why}")
            }
            AnalysisError::Invalid(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for AnalysisError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AnalysisError::Gate(e) => Some(e),
            AnalysisError::Comp(e) => Some(e),
            AnalysisError::Cache(e) => Some(e),
            AnalysisError::Journal(e) => Some(e),
            AnalysisError::Stored { .. } | AnalysisError::Invalid(_) => None,
        }
    }
}

impl From<GateError> for AnalysisError {
    fn from(e: GateError) -> Self {
        AnalysisError::Gate(e)
    }
}

impl From<CompError> for AnalysisError {
    fn from(e: CompError) -> Self {
        AnalysisError::Comp(e)
    }
}

impl From<CacheError> for AnalysisError {
    fn from(e: CacheError) -> Self {
        AnalysisError::Cache(e)
    }
}

impl From<JournalError> for AnalysisError {
    fn from(e: JournalError) -> Self {
        AnalysisError::Journal(e)
    }
}

impl From<BudgetError> for AnalysisError {
    fn from(e: BudgetError) -> Self {
        AnalysisError::Cache(CacheError::from(e))
    }
}
