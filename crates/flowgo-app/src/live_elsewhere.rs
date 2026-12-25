//! Where other samples of the workspace part live from dead cells, for a
//! live gate on samples that do not show it themselves.
//!
//! When every cell of the samples to gate lies in one group on the viability
//! dye, the dye alone cannot say whether that group took it up: cells glow by
//! themselves, and how much depends on the instrument. Other samples recorded
//! with the same settings can: those that show live and dead cells apart, and
//! else those the plate map or their name calls unstained.

use std::collections::BTreeSet;
use std::path::Path;

use flowgo_analysis::CacheSource;
use flowgo_fcs::FcsFile;
use flowgo_gate::{AutoGate, AutoSample, AutoStep, GateError, OWN_FIT_EVENTS, Placement, auto_gate_each};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::auto::scales_for;
use crate::error::AppError;
use crate::map_controls::says_unstained;
use crate::off_scale::Ready;
use crate::session::Session;

/// The most samples that are read for a gap, and the most unstained ones.
const LOOK_AT: usize = 32;
const UNSTAINED: usize = 8;
/// The fewest samples with a gap of their own that say where it is.
const WITH_GAP: usize = 3;
/// Cells hold dye from this many times on where unstained ones end. Cell
/// lines glow by themselves up to about twice as much as one another, and
/// with this the least bright dyed groups seen still lie above. FlowGo's own.
const ABOVE_UNSTAINED: f64 = 1.5;

/// The samples that said where the line of a live gate goes, when the ones
/// gated could not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Elsewhere {
    /// How many there are.
    pub samples: usize,
    /// Whether they hold no stain. Otherwise they show live and dead cells
    /// apart.
    pub unstained: bool,
}

impl Elsewhere {
    /// Who they are, in words.
    pub(crate) fn who(self) -> String {
        match (self.unstained, self.samples) {
            (true, 1) => "1 unstained sample".to_owned(),
            (true, count) => format!("{count} unstained samples"),
            (false, count) => format!("{count} other samples of the workspace"),
        }
    }

    /// How they placed the line, in a sentence.
    pub(crate) fn sentence(self) -> String {
        let who = self.who();
        let place = if self.unstained {
            format!("above the glow of {who}")
        } else {
            format!("where {who} have their gap")
        };
        format!("No sample gated here shows live and dead cells apart, so the live line goes {place}.")
    }
}

/// Up to `most` of them, evenly over the whole list.
fn evenly(ids: &[u64], most: usize) -> impl Iterator<Item = u64> + '_ {
    let count = ids.len().min(most);
    (0..count).map(move |at| ids[at * ids.len() / count])
}

/// The detector voltages of the parameters at these positions.
fn voltages(sample: &Sampled, positions: &[usize]) -> Option<Vec<Option<String>>> {
    let file = FcsFile::open(Path::new(&sample.record.path)).ok()?;
    let voltage = |at: &usize| {
        let value = file.keyword(&format!("$P{}V", at + 1)).ok().flatten()?;
        Some(value.trim().to_owned())
    };
    Some(positions.iter().map(voltage).collect())
}

impl Session {
    /// The gap between live and dead cells, as dye per unit of scatter, in
    /// samples of the workspace that are not in `gated`, and which samples
    /// said so. Nothing when there are none that can.
    pub(crate) fn live_gap_elsewhere(
        &self,
        steps: &[AutoStep],
        live: usize,
        like: &Sampled,
        gated: &BTreeSet<u64>,
    ) -> Result<Option<(f64, Elsewhere)>, AppError> {
        // The other samples are read with the matrix of the gated ones, so
        // that a dye means the same in all of them.
        let (near, far, unstained, matrix, detectors) = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            let (mut near, mut far, mut unstained) = (Vec::new(), Vec::new(), Vec::new());
            for (&id, record) in &open.samples {
                if gated.contains(&id) || record.cytometer() != like.record.cytometer() {
                    continue;
                }
                let list = if says_unstained(&record.labels(), &record.name) {
                    &mut unstained
                } else if record.plate() == like.record.plate() && record.panel == like.record.panel {
                    &mut near
                } else {
                    &mut far
                };
                list.push(id);
            }
            let matrix = open.model.matrix_of(&like.key);
            let detectors: Vec<usize> = matrix
                .filter(|_| steps[live].x >= like.file_parameters())
                .and_then(|id| open.model.matrix(id))
                .iter()
                .flat_map(|matrix| matrix.detectors())
                .filter_map(|name| like.position(name))
                .collect();
            (near, far, unstained, matrix, detectors)
        };

        let mut wanted: Vec<usize> = steps[..=live].iter().flat_map(|step| [step.x, step.y]).collect();
        wanted.extend(steps[live].size.iter().flat_map(|(x, y)| [*x, *y]));
        let measured: Vec<usize> = [steps[live].x, steps[live].y]
            .into_iter()
            .filter(|at| *at < like.file_parameters())
            .chain(detectors)
            .collect();
        let settings = voltages(like, &measured);
        let scales = scales_for(self, like, &wanted)?;
        // A sample that cannot be read, or that was recorded otherwise, has
        // nothing to say here.
        let ready = |id: u64| -> Option<Ready> {
            let sample = {
                let guard = self.lock();
                Sampled::under(guard.as_ref()?, id, matrix).ok()?
            };
            let same = wanted
                .iter()
                .chain(&measured)
                .all(|&at| sample.names.get(at).is_some() && sample.names.get(at) == like.names.get(at));
            if !same || sample.record.events < OWN_FIT_EVENTS || voltages(&sample, &measured) != settings {
                return None;
            }
            let source = self.source(&sample, &wanted).ok()?;
            Some(Ready {
                sample,
                scales: scales.clone(),
                source,
            })
        };
        let mut others: Vec<Ready> = evenly(&near, LOOK_AT).filter_map(&ready).collect();
        let room = LOOK_AT - others.len();
        others.extend(evenly(&far, room).filter_map(&ready));
        if let Some(gates) = fitted(&steps[..=live], &mut others)? {
            let apart = |gates: &&Vec<AutoGate>| {
                gates[live].fit.placement == Placement::Valley && !gates[live].fit.pooled
            };
            let samples = gates.iter().filter(apart).count();
            let usual = gates.iter().find_map(|gates| gates[live].fit.line?.usual);
            if let (WITH_GAP.., Some(gap)) = (samples, usual) {
                return Ok(Some((
                    gap,
                    Elsewhere {
                        samples,
                        unstained: false,
                    },
                )));
            }
        }

        let mut blank: Vec<Ready> = evenly(&unstained, UNSTAINED).filter_map(&ready).collect();
        let Some(gates) = fitted(&steps[..=live], &mut blank)? else {
            return Ok(None);
        };
        let mut ends: Vec<f64> = gates
            .iter()
            .filter(|gates| gates[live].fit.placement == Placement::Spread && !gates[live].fit.pooled)
            .filter_map(|gates| Some(gates[live].fit.line?.ratio))
            .filter(|ratio| *ratio > 0.0)
            .collect();
        ends.sort_unstable_by(f64::total_cmp);
        Ok(ends.get(ends.len() / 2).map(|end| {
            let from = Elsewhere {
                samples: ends.len(),
                unstained: true,
            };
            (ABOVE_UNSTAINED * end, from)
        }))
    }
}

/// The gates of these samples, or nothing when there are no samples or no
/// gate can be placed.
fn fitted(steps: &[AutoStep], group: &mut [Ready]) -> Result<Option<Vec<Vec<AutoGate>>>, AppError> {
    if group.is_empty() {
        return Ok(None);
    }
    let mut samples: Vec<AutoSample<'_, CacheSource>> = group
        .iter_mut()
        .map(|ready| AutoSample {
            scales: &ready.scales,
            source: &mut ready.source,
            parent: None,
        })
        .collect();
    match auto_gate_each(steps, &mut samples, OWN_FIT_EVENTS) {
        Ok(gates) => Ok(Some(gates)),
        Err(GateError::AutoGate(_)) => Ok(None),
        Err(other) => Err(other.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_are_taken_from_all_over_the_list() {
        let ids: Vec<u64> = (0..100).collect();
        assert_eq!(evenly(&ids, 4).collect::<Vec<_>>(), [0, 25, 50, 75]);
        assert_eq!(evenly(&ids[..3], 32).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(evenly(&[], 32).count(), 0);
    }
}
