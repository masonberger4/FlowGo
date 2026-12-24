//! Light in the samples that no row of the matrix explains.
//!
//! A matrix knows the stains it was given controls for and the glow of the
//! unstained cells. A dye nobody named as a control is in neither, and
//! unmixing does not leave its light over in a place where it would be
//! seen: it shares it out among the other stains. The controls cannot show
//! this, because they were what the matrix was made from. The samples can.
//!
//! [`Leftover`] takes one sample after the other and
//!
//! 1. takes out of every event what the rows of the matrix can make up, and
//!    finds the direction in detector space in which the sample then has
//!    the most light more than the unstained events, as
//!    [`carried`](crate::carried) does for a dim stain;
//! 2. keeps the samples in which enough events lie further along it than
//!    nearly all unstained ones;
//! 3. sets aside the samples where this is noise: a bright stain is measured
//!    with an error that grows with it, which no row explains either, but
//!    it is small beside the stain and goes both ways;
//! 4. sets aside the samples whose strongest detector along it reads *less*
//!    than the rows say. A dye adds light where it shines. A detector that
//!    reads low is another fault: after a very bright event some detectors
//!    fall below zero;
//! 5. looks for the direction most of the others share.
//!
//! One sample says little. The glow of cells differs from day to day and
//! from one kind to the next, so even an unstained sample that was not
//! among the controls often has a direction of its own. But that is another
//! one in every sample, while a dye has the same in all. So a leftover is
//! only reported when a good part of the samples agree on it.

use crate::autofluor::UnstainedEvents;
use crate::carried::{CarriedOptions, Glow, Reference, median_share_beyond};
use crate::error::CompError;
use crate::matrix::SpilloverMatrix;
use crate::quality::cosine;

/// Choices in reporting light no row explains.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeftoverOptions {
    /// When a sample counts as having such light, and when two samples
    /// agree on it.
    pub sample: CarriedOptions,
    /// The share of the samples that must agree. Default 0.25.
    pub min_share: f64,
    /// The fewest samples that must agree. Default 3.
    pub min_samples: usize,
    /// The least share of the light of an event, as in
    /// [`Unexplained::share`]. Default 0.03.
    pub min_light: f64,
    /// How far events must lie beyond nearly all unstained ones, summed
    /// over the events, against how far others lie beyond them the other
    /// way. Summed and not counted, because in a sample with a very bright
    /// stain many dim cells read a little low. Default 1.25.
    pub one_sided: f64,
}

impl Default for LeftoverOptions {
    fn default() -> Self {
        LeftoverOptions {
            sample: CarriedOptions::default(),
            min_share: 0.25,
            min_samples: 3,
            min_light: 0.03,
            one_sided: 1.25,
        }
    }
}

/// Light that no row of the matrix explains, found in many samples alike.
#[derive(Clone, Debug, PartialEq)]
pub struct Unexplained {
    /// The samples that carry it, by the order they were looked at.
    pub samples: Vec<usize>,
    /// What is left of it in every detector once the matrix has taken its
    /// part, as a vector of length 1. Not the whole signature of a dye: the
    /// part that the rows can make up is missing from it.
    pub direction: Vec<f64>,
    /// How much of the light of an event that carries it stays unexplained:
    /// the length of what is left over the length of the event, in the
    /// middle of the events and then of the samples.
    pub share: f64,
}

struct Found {
    sample: usize,
    direction: Vec<f64>,
    share: f64,
}

/// The look for light that no row of a matrix explains. See the
/// [module](self) for the method.
pub struct Leftover<'a> {
    reference: Option<Reference<'a>>,
    detectors: &'a [String],
    options: LeftoverOptions,
    given: usize,
    looked_at: usize,
    found: Vec<Found>,
}

impl<'a> Leftover<'a> {
    /// Starts the look at samples unmixed with `matrix`. `unstained` holds
    /// events of the unstained controls, over the matrix's detectors in any
    /// order; it decides the order of [`Unexplained::direction`].
    pub fn new(
        matrix: &SpilloverMatrix,
        unstained: &'a UnstainedEvents,
        options: LeftoverOptions,
    ) -> Result<Leftover<'a>, CompError> {
        let detectors = unstained.detectors();
        let order: Vec<usize> = detectors
            .iter()
            .map(|name| {
                matrix
                    .detector_index(name)
                    .ok_or_else(|| CompError::Mismatch(format!("the matrix has no detector {name:?}")))
            })
            .collect::<Result<_, _>>()?;
        if order.len() != matrix.detectors().len() {
            return Err(CompError::Mismatch(
                "the unstained events lack a detector of the matrix".into(),
            ));
        }
        let rows: Vec<Vec<f64>> = (0..matrix.outputs().len())
            .filter_map(|at| matrix.row(at))
            .map(|row| order.iter().map(|at| row[*at]).collect())
            .collect();
        Ok(Leftover {
            reference: Reference::new(unstained, Glow::spanned(rows.iter().map(Vec::as_slice))),
            detectors,
            options,
            given: 0,
            looked_at: 0,
            found: Vec::new(),
        })
    }

    /// Looks at the events of the next sample, over the same detectors in
    /// the same order as the unstained events.
    pub fn look(&mut self, events: &UnstainedEvents) -> Result<(), CompError> {
        if events.detectors() != self.detectors {
            return Err(CompError::Mismatch(
                "the sample has other detectors than the unstained events".into(),
            ));
        }
        let sample = self.given;
        self.given += 1;
        let Some(reference) = &self.reference else {
            return Ok(());
        };
        if events.len() < self.options.sample.min_events {
            return Ok(());
        }
        self.looked_at += 1;
        let Some(look) = reference.look(events, &self.options.sample) else {
            return Ok(());
        };
        let most = |sign: f64| look.direction.iter().map(|x| sign * x).fold(0.0, f64::max);
        if most(1.0) <= most(-1.0) || look.one_sided < self.options.one_sided {
            return Ok(());
        }
        let share = median_share_beyond(reference, events, &look);
        if share.is_nan() || share < self.options.min_light {
            return Ok(());
        }
        self.found.push(Found {
            sample,
            share,
            direction: look.direction,
        });
        Ok(())
    }

    /// How many of the samples given had enough events to be judged.
    pub fn looked_at(&self) -> usize {
        self.looked_at
    }

    /// The light that enough of the samples have in common, or `None`.
    pub fn finish(&self) -> Option<Unexplained> {
        let agrees = |a: &Found, b: &Found| cosine(&a.direction, &b.direction) >= self.options.sample.agree;
        let group = self
            .found
            .iter()
            .map(|anchor| {
                self.found
                    .iter()
                    .filter(|other| agrees(anchor, other))
                    .collect::<Vec<&Found>>()
            })
            .max_by_key(Vec::len)?;
        if group.len() < self.options.min_samples
            || (group.len() as f64) < self.options.min_share * self.looked_at as f64
        {
            return None;
        }
        let mut direction = vec![0.0; self.detectors.len()];
        for found in &group {
            direction
                .iter_mut()
                .zip(&found.direction)
                .for_each(|(sum, x)| *sum += x);
        }
        let length = direction.iter().map(|x| x * x).sum::<f64>().sqrt();
        direction.iter_mut().for_each(|x| *x /= length);
        let mut shares: Vec<f64> = group.iter().map(|found| found.share).collect();
        Some(Unexplained {
            samples: group.iter().map(|found| found.sample).collect(),
            direction,
            share: crate::controls::median(&mut shares).unwrap_or(f64::NAN),
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::matrix::Output;

    const NAMES: [&str; 5] = ["A", "B", "C", "D", "E"];
    const GLOW: [f64; 5] = [1.0, 0.8, 0.5, 0.3, 0.1];
    const STAIN: [f64; 5] = [0.0, 0.1, 1.0, 0.5, 0.2];

    /// Cells that glow, half of which have `more` on top, with an even
    /// wobble in every detector.
    fn cells(seed: usize, more: [f64; 5]) -> UnstainedEvents {
        let names: Vec<String> = NAMES.iter().map(|name| (*name).to_owned()).collect();
        let columns: Vec<Vec<f64>> = (0..5)
            .map(|j| {
                (0..1_000)
                    .map(|at| {
                        let own = 200.0 + (at * 7 % 100) as f64;
                        let wobble = ((at * (31 + 12 * j) + seed * 17) % 41) as f64 - 20.0;
                        let more = if at % 2 == 0 { more[j] } else { 0.0 };
                        own * GLOW[j] + wobble / 4.0 + more
                    })
                    .collect()
            })
            .collect();
        let mut events = UnstainedEvents::new(&names).unwrap();
        events
            .push(&columns.iter().map(Vec::as_slice).collect::<Vec<&[f64]>>())
            .unwrap();
        events
    }

    fn found(samples: &[[f64; 5]]) -> (usize, Option<Unexplained>) {
        let matrix = SpilloverMatrix::new(
            "m",
            vec![Output::new("C"), Output::new("A")],
            NAMES.iter().map(|name| (*name).to_owned()).collect(),
            STAIN.iter().chain(&GLOW).copied().collect(),
        )
        .unwrap();
        let unstained = cells(0, [0.0; 5]);
        let mut leftover = Leftover::new(&matrix, &unstained, LeftoverOptions::default()).unwrap();
        for (at, more) in samples.iter().enumerate() {
            leftover.look(&cells(at + 1, *more)).unwrap();
        }
        (leftover.looked_at(), leftover.finish())
    }

    #[test]
    fn light_most_samples_share_is_found_where_it_shines() {
        let dye = [0.0, 0.0, 10.0, 20.0, 100.0];
        let stained = STAIN.map(|x| 500.0 * x);
        let (looked_at, light) = found(&[dye, stained, dye, [0.0; 5], dye, stained]);
        assert_eq!(looked_at, 6);
        let light = light.unwrap();
        assert_eq!(light.samples, [0, 2, 4]);
        assert!(light.direction[4] > 0.9, "{:?}", light.direction);
        assert!(light.share > 0.1, "{}", light.share);
    }

    #[test]
    fn light_the_rows_explain_or_few_samples_carry_is_not_reported() {
        let dye = [0.0, 0.0, 10.0, 20.0, 100.0];
        assert_eq!(found(&[STAIN.map(|x| 500.0 * x); 4]).1, None);
        assert_eq!(found(&[dye, dye, [0.0; 5], [0.0; 5]]).1, None);
        let mut many = [[0.0; 5]; 16];
        many[..3].fill(dye);
        assert_eq!(found(&many).1, None);
    }

    #[test]
    fn a_detector_that_reads_low_is_not_a_dye() {
        assert_eq!(found(&[[0.0, 0.0, 0.0, 0.0, -80.0]; 6]).1, None);
    }

    #[test]
    fn noise_that_goes_both_ways_is_not_a_dye() {
        // Off by about as much either way, a third of the light of the event.
        let names: Vec<String> = NAMES.iter().map(|name| (*name).to_owned()).collect();
        let matrix = SpilloverMatrix::new("m", vec![Output::new("A")], names.clone(), GLOW.to_vec()).unwrap();
        let unstained = cells(0, [0.0; 5]);
        let mut leftover = Leftover::new(&matrix, &unstained, LeftoverOptions::default()).unwrap();
        for seed in 1..5 {
            let (up, down) = (
                cells(seed, [0.0, 0.0, 0.0, 0.0, 150.0]),
                cells(seed, [0.0, 0.0, 0.0, 0.0, -140.0]),
            );
            let both: Vec<Vec<f64>> = (0..5)
                .map(|j| {
                    (0..up.len())
                        .map(|at| if at % 4 < 2 { up.event(at) } else { down.event(at) }.unwrap()[j])
                        .collect()
                })
                .collect();
            let mut events = UnstainedEvents::new(&names).unwrap();
            events
                .push(&both.iter().map(Vec::as_slice).collect::<Vec<&[f64]>>())
                .unwrap();
            leftover.look(&events).unwrap();
        }
        assert_eq!(leftover.finish(), None);
    }
}
