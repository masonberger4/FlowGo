//! The evaluations of the open samples, kept inside the memory budget.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use flowgo_cache::MemoryBudget;
use flowgo_cache::pool::{Charged, Pool};
use flowgo_gate::{CHUNK_EVENTS, Evaluation, EventSource, GatingTree, Rule, Scales, Update};

use crate::error::AnalysisError;

/// An evaluation held by [`Evaluations`]. It reads like an
/// [`Evaluation`], and its memory stays charged to the budget for as long
/// as it is held.
pub type Held = Arc<Charged<Evaluation>>;

/// The latest [`Evaluation`] of every sample that has been looked at.
///
/// An evaluation costs one bit per event per population, which adds up
/// over a large experiment, so each one is charged to the
/// [`MemoryBudget`], and so is the memory in use while one is computed,
/// which is asked for together with it in one request and given back when
/// the computing is done. When the budget needs the room it drops the
/// evaluations that were used longest ago. A dropped evaluation is simply
/// computed again the next time its sample is looked at.
///
/// [`evaluate`](Self::evaluate) starts from the sample's last evaluation
/// when there is one, so an edit computes only what it changed.
pub struct Evaluations {
    /// Keyed by sample and by a number that goes up with every new
    /// evaluation, since a pool never replaces a value in place.
    pool: Arc<Pool<(String, u64), Evaluation>>,
    latest: Mutex<HashMap<String, u64>>,
    next: AtomicU64,
}

impl Evaluations {
    /// An empty set that charges `budget`. A new evaluation waits up to
    /// `wait` for memory that other threads are using.
    pub fn new(budget: &MemoryBudget, wait: Duration) -> Evaluations {
        Evaluations {
            pool: Pool::new(budget, wait),
            latest: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        }
    }

    /// The evaluation of `tree` for the sample named `sample`, and what
    /// had to be computed to get it.
    ///
    /// `sample` is any name that is the sample's alone, such as its id in
    /// the workspace. `source` must be that sample's events.
    ///
    /// # Errors
    ///
    /// When the gates cannot be evaluated, the events cannot be read, or
    /// the budget has no room for the evaluation even after dropping
    /// everything that is not in use.
    pub fn evaluate<S: EventSource + ?Sized>(
        &self,
        sample: &str,
        tree: &GatingTree,
        scales: &Scales,
        source: &mut S,
    ) -> Result<(Held, Update), AnalysisError> {
        let previous = self.get(sample);
        if let Some(previous) = &previous
            && previous.is_current(tree, scales, source)
        {
            let update = Update {
                kept: tree.len(),
                ..Update::default()
            };
            return Ok((Arc::clone(previous), update));
        }
        let generation = self.next.fetch_add(1, Ordering::Relaxed);
        let key = (sample.to_owned(), generation);
        let bytes = bytes_needed(tree, source.event_count());
        let mut update = Update::default();
        let held =
            self.pool
                .get_or_load_sized(&key, bytes, || -> Result<(Evaluation, u64), AnalysisError> {
                    let empty = Evaluation::empty();
                    let previous = previous.as_ref().map_or(&empty, |held| &***held);
                    let (evaluation, done) = tree.updated(scales, source, previous)?;
                    update = done;
                    // The blocks and the drawn gates are gone now. The masks stay.
                    let kept = evaluation.mask_bytes() + PER_POPULATION * evaluation.len() as u64;
                    Ok((evaluation, kept))
                })?;
        self.lock().insert(sample.to_owned(), generation);
        self.pool
            .remove_where(|(name, other)| name == sample && *other != generation);
        Ok((held, update))
    }

    /// The sample's latest evaluation, if it is still in memory. It may be
    /// out of date; [`evaluate`](Self::evaluate) is what brings it up to
    /// date.
    pub fn get(&self, sample: &str) -> Option<Held> {
        let generation = *self.lock().get(sample)?;
        self.pool.get(&(sample.to_owned(), generation))
    }

    /// Drops the sample's evaluation, for a sample that was closed.
    pub fn forget(&self, sample: &str) {
        self.lock().remove(sample);
        self.pool.remove_where(|(name, _)| name == sample);
    }

    /// Drops every evaluation.
    pub fn clear(&self) {
        self.lock().clear();
        self.pool.clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, u64>> {
        self.latest.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Charged for each population on top of its mask, for its definition.
const PER_POPULATION: u64 = 1024;

/// What evaluating `tree` over `events` events takes: the masks that stay,
/// and the blocks and drawn gates that are in use while it runs.
fn bytes_needed(tree: &GatingTree, events: u64) -> u64 {
    let block = events.min(CHUNK_EVENTS as u64);
    let mask = events.div_ceil(64) * 8;
    let mut bytes = 8 * block;
    for population in tree.populations() {
        bytes += mask + PER_POPULATION;
        if let Rule::Gate(gate) = &population.rule {
            let side = u64::from(gate.resolution) + 1;
            // Two axes of 16-bit bins, and the gate drawn on its grid.
            bytes += 4 * block + side * side / 8;
        }
    }
    bytes
}
