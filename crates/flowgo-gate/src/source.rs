//! Where the engine reads event values from.

use std::fmt;

use crate::error::{GateError, SourceError};
use crate::gate::ParameterId;

/// The events of one sample, read a block of one parameter at a time.
///
/// The engine never asks for a whole column. It walks the sample in blocks
/// of [`CHUNK_EVENTS`](crate::CHUNK_EVENTS) events and reads only the
/// parameters the gates and statistics name, so an implementation backed by
/// FlowGo's event cache keeps memory flat however large the file is.
///
/// Values are in data units: the FCS values, divided by the cytometer's
/// FlowJo rescale where there is one (see `flowgo_fcs::scale`).
pub trait EventSource {
    /// Events in the sample.
    fn event_count(&self) -> u64;

    /// Fills `out` with the values of `parameter` for the events from
    /// `first_event` on. The engine only asks for events that exist.
    fn read(&mut self, parameter: ParameterId, first_event: u64, out: &mut [f64]) -> Result<(), SourceError>;

    /// A number that stands for the values of `parameter`: whenever two
    /// calls return the same number, the values are the same.
    ///
    /// [`GatingTree::update`](crate::GatingTree::update) uses it to tell
    /// that a parameter's values changed under an evaluation, as the values
    /// of a compensated parameter do when its matrix is edited. A source
    /// whose values never change keeps this default.
    fn fingerprint(&self, parameter: ParameterId) -> u128 {
        let _ = parameter;
        0
    }
}

/// A sample held in memory, one vector per parameter. For small samples and
/// for tests.
#[derive(Debug, Clone, PartialEq)]
pub struct Columns {
    columns: Vec<Vec<f64>>,
}

impl Columns {
    /// Wraps the columns. They must all have the same length.
    pub fn new(columns: Vec<Vec<f64>>) -> Result<Columns, GateError> {
        let events = columns.first().map_or(0, Vec::len);
        if columns.iter().any(|c| c.len() != events) {
            return Err(GateError::InvalidGate(
                "the columns of a sample differ in length".into(),
            ));
        }
        Ok(Columns { columns })
    }
}

impl EventSource for Columns {
    fn event_count(&self) -> u64 {
        self.columns.first().map_or(0, Vec::len) as u64
    }

    fn read(&mut self, parameter: ParameterId, first_event: u64, out: &mut [f64]) -> Result<(), SourceError> {
        let missing = || -> SourceError {
            Box::new(OutOfRange {
                parameter,
                first_event,
            })
        };
        let column = self.columns.get(parameter).ok_or_else(missing)?;
        let first = usize::try_from(first_event).map_err(|_| missing())?;
        let values = first
            .checked_add(out.len())
            .and_then(|end| column.get(first..end))
            .ok_or_else(missing)?;
        out.copy_from_slice(values);
        Ok(())
    }
}

/// A read past what a [`Columns`] sample holds.
#[derive(Debug)]
struct OutOfRange {
    parameter: ParameterId,
    first_event: u64,
}

impl fmt::Display for OutOfRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the sample has no parameter {} with events from {}",
            self.parameter, self.first_event
        )
    }
}

impl std::error::Error for OutOfRange {}
