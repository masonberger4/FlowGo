//! The events to cluster: one column per parameter, already on the scale
//! the clustering should see (for example after the plot's axis transform).

use crate::ClusterError;

/// Borrowed event columns, one slice per parameter, all the same length.
#[derive(Debug, Clone, Copy)]
pub struct Events<'a> {
    columns: &'a [&'a [f64]],
    len: usize,
}

impl<'a> Events<'a> {
    /// Checks that there is at least one column, that all have the same
    /// length and that every value is finite.
    pub fn new(columns: &'a [&'a [f64]]) -> Result<Self, ClusterError> {
        let first = columns.first().ok_or(ClusterError::NoColumns)?;
        let len = first.len();
        for (c, col) in columns.iter().enumerate() {
            if col.len() != len {
                return Err(ClusterError::UnevenColumns {
                    expected: len,
                    column: c,
                    found: col.len(),
                });
            }
            if let Some(e) = col.iter().position(|v| !v.is_finite()) {
                return Err(ClusterError::NotFinite { column: c, event: e });
            }
        }
        Ok(Self { columns, len })
    }

    /// Number of events.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether there are no events.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of parameters.
    pub fn dims(&self) -> usize {
        self.columns.len()
    }

    /// Copies event `i` into `out` (length [`Self::dims`]).
    pub(crate) fn event_into(&self, i: usize, out: &mut [f64]) {
        for (o, col) in out.iter_mut().zip(self.columns) {
            *o = col[i];
        }
    }
}
