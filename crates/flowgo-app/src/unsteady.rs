//! Live gates that decide a stain's median by a hair.
//!
//! Unmixing never sorts the light of two dyes perfectly. With a good matrix
//! about 1% of a bright stain is still added to, or taken off, the viability
//! dye. In a dim cell that is nothing. In a very bright one it can be more
//! than the dye a live cell may have, so the live gate keeps the cell or
//! leaves it out by the error of the matrix. Where such cells are many, the
//! stain's median hangs on them.
//!
//! So each live gate on an unmixed dye is asked again with 1% of a stain
//! more and 1% less in the dye. When the median of that stain in the gate
//! then moves by more than half, the gate is marked as worth a look. The
//! gate and the values stay as they are: which of the answers is right
//! cannot be told from the cells.
//!
//! Cells off the instrument's scale are not asked again: their dye is not
//! the unmixed one (see [`crate::off_scale`]). The limits below are
//! FlowGo's own.

use flowgo_gate::{AutoGate, AutoSample, ParameterId, auto_members};

use crate::auto::scales_for;
use crate::doubtful::{FEW_EVENTS, stains};
use crate::error::AppError;
use crate::off_scale::{Ready, each_block};
use crate::session::Session;

/// The part of a stain's light that may be read as dye, or taken off it.
const LEAK: f64 = 0.01;
/// How far the median may move, as a share of itself.
const MOVES: f64 = 0.5;
/// How far it has to move along the stain's axis, as a share of its length.
const OF_AXIS: f64 = 0.02;

/// A stain whose median in a live gate hangs on how well the dye was told
/// from it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unsteady {
    /// Its label, or else its parameter's name.
    stain: String,
    /// How far its median moves, as a share of itself.
    moves: f64,
}

impl Session {
    /// The stain whose median in a live gate hangs most on the unmixing.
    /// `gates` are those of the sample in their order, `live` is the place
    /// of the live gate and `dye` the unmixed dye it is on, itself or
    /// corrected for cells off scale.
    pub(crate) fn unsteady(
        &self,
        ready: &mut Ready,
        gates: &[AutoGate],
        live: usize,
        (dye, size): (ParameterId, ParameterId),
    ) -> Result<Option<Unsteady>, AppError> {
        let unmixed = ready.sample.file_parameters()..ready.sample.matrix_end();
        let Some(line) = gates[live].fit.line.filter(|line| line.per_scatter) else {
            return Ok(None);
        };
        if !unmixed.contains(&dye) || gates[live].fit.inside_events < FEW_EVENTS {
            return Ok(None);
        }
        let stains = stains(&ready.sample);
        let mut columns = vec![dye, size];
        columns.extend(&stains);
        // The gates above may be on parameters the source of the live gate
        // does not hold.
        let mut needed = columns.clone();
        for gate in &gates[..live] {
            let (x, y) = gate.gate.parameters();
            needed.extend(std::iter::once(x).chain(y));
        }
        let mut source = self.source(&ready.sample, &needed)?;
        let mut parent = None;
        for gate in &gates[..live] {
            let mut sample = AutoSample {
                scales: &ready.scales,
                source: &mut source,
                parent: parent.as_ref(),
            };
            parent = Some(auto_members(&gate.gate, &mut sample)?);
        }
        let mut sample = AutoSample {
            scales: &ready.scales,
            source: &mut ready.source,
            parent: parent.as_ref(),
        };
        let inside = auto_members(&gates[live].gate, &mut sample)?;

        // What the gate reads, which is not the unmixed dye off scale.
        let (read, _) = gates[live].gate.parameters();
        let mut used = Vec::with_capacity(inside.len());
        each_block(&mut ready.source, &[read], |_, columns| {
            used.extend_from_slice(columns[0]);
        })?;
        // The cells of each stain in the gate, with more and with less dye.
        let mut kept: Vec<[Vec<f64>; 3]> = vec![Default::default(); stains.len()];
        each_block(&mut source, &columns, |first, columns| {
            for at in 0..columns[0].len() {
                let event = first + at;
                if parent.as_ref().is_some_and(|parent| !parent.contains(event)) {
                    continue;
                }
                let (dye, most) = (columns[0][at], line.ratio * columns[1][at]);
                let is_in = inside.contains(event);
                for (kept, stain) in kept.iter_mut().zip(&columns[2..]) {
                    let stain = stain[at];
                    if is_in {
                        kept[0].push(stain);
                    }
                    for (kept, share) in kept[1..].iter_mut().zip([LEAK, -LEAK]) {
                        // The gate follows the line by the plot's grid, so
                        // only cells that change sides are taken from it.
                        let crosses = used[event] == dye && (dye <= most) != (dye + share * stain <= most);
                        if is_in != crosses {
                            kept.push(stain);
                        }
                    }
                }
            }
        })?;

        let scales = scales_for(self, &ready.sample, &stains)?;
        let mut most: Option<Unsteady> = None;
        for (&stain, mut kept) in stains.iter().zip(kept) {
            let [Some(now), more, less] = [0, 1, 2].map(|at| median(&mut kept[at])) else {
                continue;
            };
            let Some(scale) = scales.get(stain) else { continue };
            let at = |value: f64| scale.position(value).clamp(0.0, 1.0);
            let moves = [more, less]
                .into_iter()
                .flatten()
                // Near zero, half of a median is noise.
                .filter(|other| (at(*other) - at(now)).abs() >= OF_AXIS)
                .map(|other| ((other - now) / now).abs())
                .filter(|moves| *moves > MOVES && moves.is_finite())
                .fold(0.0, f64::max);
            if moves > most.as_ref().map_or(0.0, |most| most.moves) {
                let label = ready.sample.described(stain).0;
                most = Some(Unsteady {
                    stain: label.unwrap_or(&ready.sample.names[stain]).to_owned(),
                    moves,
                });
            }
        }
        Ok(most)
    }
}

impl Unsteady {
    /// Why the gate is worth a look, in words.
    pub(crate) fn doubt(&self) -> String {
        format!(
            "The median of {stain} depends on the unmixing: with {:.0}% of {stain} more or less in the dye, the gate would keep other bright cells and the median would move by up to {:.0}%.",
            100.0 * LEAK,
            100.0 * self.moves,
            stain = self.stain,
        )
    }
}

/// The median of these values. None of none.
fn median(values: &mut [f64]) -> Option<f64> {
    let middle = values.len() / 2;
    if values.is_empty() {
        return None;
    }
    let (below, &mut upper, _) = values.select_nth_unstable_by(middle, f64::total_cmp);
    let lower = below.iter().copied().max_by(f64::total_cmp);
    Some(match lower.filter(|_| values.len() % 2 == 0) {
        Some(lower) => (lower + upper) / 2.0,
        None => upper,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_median_is_the_middle_value_or_between_the_two() {
        assert_eq!(median(&mut [5.0, 1.0, 3.0]), Some(3.0));
        assert_eq!(median(&mut [5.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(median(&mut []), None);
    }
}
