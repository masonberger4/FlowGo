//! A population's events counted into the bins of one parameter, for the
//! platforms that fit a model to a histogram (cell cycle, proliferation).

use flowgo_gate::{CHUNK_EVENTS, EventSource};

use crate::analysis::Sampled;
use crate::error::AppError;
use crate::plot::{check_mask, read_error, selected};
use crate::session::Session;

/// The counts, and where the events that are not in them went.
pub(crate) struct Binned {
    /// Events in each bin.
    pub counts: Vec<f64>,
    /// Events of the population.
    pub events: u64,
    /// Events in the bins.
    pub on_scale: u64,
    /// Events under the low end.
    pub below: u64,
    /// Events at the high end or over it.
    pub above: u64,
    /// Events whose value is not a number.
    pub no_number: u64,
}

impl Session {
    /// Counts the events of a population with a value from `min` up to, not
    /// including, `max`. `bin_of` gives a value's place on the axis in bins.
    /// The events are read one block at a time.
    pub(crate) fn binned(
        &self,
        sample: &Sampled,
        population: Option<u64>,
        position: usize,
        (min, max): (f64, f64),
        bins: usize,
        bin_of: impl Fn(f64) -> f64,
    ) -> Result<Binned, AppError> {
        let (mask, _) = self.population_mask(sample, population, &[position])?;
        let mut source = self.source(sample, &[position])?;
        let total = source.event_count();
        check_mask(mask.as_ref(), total)?;
        let mut binned = Binned {
            counts: vec![0.0; bins],
            events: mask.as_ref().map_or(total, |m| m.count()),
            on_scale: 0,
            below: 0,
            above: 0,
            no_number: 0,
        };
        let mut xs = vec![0.0; CHUNK_EVENTS];
        let mut first = 0_u64;
        while first < total {
            let len = (total - first).min(CHUNK_EVENTS as u64) as usize;
            let xs = &mut xs[..len];
            source.read(position, first, xs).map_err(|e| read_error(&e))?;
            selected(mask.as_ref(), first as usize, len, |place| {
                let x = xs[place];
                if !x.is_finite() {
                    binned.no_number += 1;
                } else if x < min {
                    binned.below += 1;
                } else if x >= max {
                    binned.above += 1;
                } else {
                    let bin = (bin_of(x).max(0.0) as usize).min(bins - 1);
                    binned.counts[bin] += 1.0;
                    binned.on_scale += 1;
                }
            });
            first += len as u64;
        }
        Ok(binned)
    }
}
