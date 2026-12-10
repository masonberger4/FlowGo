//! The one error type of the gating engine.

use std::fmt;

use crate::tree::PopulationId;

/// An error from the event source, passed through unchanged.
pub type SourceError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Everything that can go wrong while defining or evaluating gates.
///
/// Nothing in this crate panics on bad input. A gate that cannot be
/// evaluated is an error for that gate, never a crash.
#[derive(Debug)]
#[non_exhaustive]
pub enum GateError {
    /// The settings of an axis scale cannot be used, with the reason.
    InvalidScale(String),
    /// A workspace names a scale this engine does not have, such as FlowJo's
    /// `miltenyi`. The name is the one in the workspace.
    UnsupportedScale(String),
    /// A gate definition cannot be used, with the reason.
    InvalidGate(String),
    /// A gate or statistic needs the axis scale of this parameter, and the
    /// sample has none for it.
    MissingScale(usize),
    /// The gate resolution is outside 1 to 4096, or does not divide the 4096
    /// channels of a biexponential axis.
    UnsupportedResolution(u32),
    /// A population with this id is already in the tree.
    DuplicatePopulation(PopulationId),
    /// A population names a parent or an operand that is not in the tree, or
    /// that comes after it.
    UnknownPopulation(PopulationId),
    /// The evaluation was made from a different tree or a different sample.
    StaleEvaluation,
    /// The sample has more events than this machine can address.
    TooManyEvents(u64),
    /// Bytes that should hold a gate, a rule, a population or a scale do
    /// not, with the reason.
    InvalidEncoding(String),
    /// No gate could be placed automatically, with the reason: too few
    /// events on the plot, or settings that cannot be used.
    AutoGate(String),
    /// The event source failed.
    Source(SourceError),
}

impl fmt::Display for GateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GateError::InvalidScale(why) => write!(f, "invalid axis scale: {why}"),
            GateError::UnsupportedScale(name) => write!(f, "the axis scale \"{name}\" is not supported"),
            GateError::InvalidGate(why) => write!(f, "invalid gate: {why}"),
            GateError::MissingScale(parameter) => write!(f, "parameter {parameter} has no axis scale"),
            GateError::UnsupportedResolution(n) => write!(f, "gate resolution {n} is not supported"),
            GateError::DuplicatePopulation(id) => write!(f, "population {} is already in the tree", id.0),
            GateError::UnknownPopulation(id) => {
                write!(
                    f,
                    "population {} is not in the tree before the one that names it",
                    id.0
                )
            }
            GateError::StaleEvaluation => write!(f, "the evaluation does not belong to this tree and sample"),
            GateError::TooManyEvents(n) => write!(f, "{n} events are more than this machine can address"),
            GateError::InvalidEncoding(why) => write!(f, "stored definition cannot be read: {why}"),
            GateError::AutoGate(why) => write!(f, "no gate was placed automatically: {why}"),
            GateError::Source(e) => write!(f, "reading events failed: {e}"),
        }
    }
}

impl std::error::Error for GateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            GateError::Source(e) => Some(e.as_ref()),
            _ => None,
        }
    }
}
