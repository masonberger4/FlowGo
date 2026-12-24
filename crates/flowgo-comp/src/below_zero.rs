//! Detectors that read below zero in the cells of a sample.
//!
//! A cell can only add light, so its reading in a detector is what the cell
//! gives off, give or take the noise. Where even the dimmest unstained cells
//! read above zero, no stain and no lack of one can bring a cell below it.
//! When cells do read below zero there, the instrument took away more than
//! it should have, and least squares passes the missing light on: the
//! stains that shine in that detector come out too low.
//!
//! [`BelowZero`] holds samples against the unstained events. Only cells
//! count, on both sides: events whose light, over all detectors together, is
//! a fair part of an unstained cell's. Debris gives off next to none, reads
//! low in every detector alike once the background is taken off, and fills
//! wells that hold few cells. The look judges the
//! detectors in which nearly all unstained events read above zero, which
//! leaves out those where the glow is so weak that noise alone crosses it.
//! An event reads low there when it is further below zero than a part of
//! what an unstained event reads in the middle. A sample is reported when
//! enough of its cells read low in the same detector.
//!
//! Unlike light that no row explains ([`leftover`](crate::leftover)), this
//! needs no agreement between samples: the readings are wrong whatever the
//! other samples show. It looks at the raw values and does not depend on
//! the matrix.

use crate::autofluor::UnstainedEvents;
use crate::error::CompError;

/// Choices in reporting detectors that read below zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BelowZeroOptions {
    /// An event counts as a cell when its light, summed over the detectors,
    /// is at least this part of the median of the unstained events.
    /// Default 0.1.
    pub min_light: f64,
    /// A detector is judged when at most this share of the unstained cells
    /// reads zero or less in it. Default 0.005.
    pub unstained_share: f64,
    /// How far below zero a cell must read, as a part of the median of the
    /// unstained cells in the detector. Default 0.25.
    pub depth: f64,
    /// The share of a sample's cells that must read low in one detector.
    /// Default 0.05.
    pub min_share: f64,
    /// The fewest cells that must read low in it. Default 20.
    pub min_events: usize,
}

impl Default for BelowZeroOptions {
    fn default() -> Self {
        BelowZeroOptions {
            min_light: 0.1,
            unstained_share: 0.005,
            depth: 0.25,
            min_share: 0.05,
            min_events: 20,
        }
    }
}

/// The cells of one sample that read below zero.
#[derive(Clone, Debug, PartialEq)]
pub struct Low {
    /// The detectors in which enough cells read low, as positions in
    /// [`UnstainedEvents::detectors`], and the share of the cells that do.
    /// The largest share first, and never empty.
    pub detectors: Vec<(usize, f64)>,
}

/// The look for detectors that read below zero. See the [module](self) for
/// the method.
pub struct BelowZero<'a> {
    detectors: &'a [String],
    /// The light from which an event counts as a cell.
    light: f64,
    /// The value under which a cell reads low, for a detector that is
    /// judged.
    floors: Vec<Option<f64>>,
    options: BelowZeroOptions,
}

/// The light of an event over all detectors together.
fn light_of(event: &[f64]) -> f64 {
    event.iter().sum()
}

impl<'a> BelowZero<'a> {
    /// Takes from the unstained events which detectors can be judged.
    pub fn new(unstained: &'a UnstainedEvents, options: BelowZeroOptions) -> BelowZero<'a> {
        let events = || (0..unstained.len()).filter_map(|at| unstained.event(at));
        let mut lights: Vec<f64> = events().map(light_of).collect();
        // Without light in the unstained events there is nothing to judge by.
        let light = crate::controls::median(&mut lights)
            .filter(|light| *light > 0.0)
            .map_or(f64::INFINITY, |light| options.min_light * light);
        let cells: Vec<&[f64]> = events().filter(|event| light_of(event) >= light).collect();
        let floors = (0..unstained.detectors().len())
            .map(|at| {
                let mut values: Vec<f64> = cells.iter().map(|event| event[at]).collect();
                let dark = values.iter().filter(|value| **value <= 0.0).count();
                if dark as f64 > options.unstained_share * cells.len() as f64 {
                    return None;
                }
                let middle = crate::controls::median(&mut values)?;
                (middle > 0.0).then_some(-options.depth * middle)
            })
            .collect();
        BelowZero {
            detectors: unstained.detectors(),
            light,
            floors,
            options,
        }
    }

    /// Looks at the events of a sample, over the same detectors in the same
    /// order as the unstained events. `None` when too few read low.
    pub fn look(&self, events: &UnstainedEvents) -> Result<Option<Low>, CompError> {
        if events.detectors() != self.detectors {
            return Err(CompError::Mismatch(
                "the sample has other detectors than the unstained events".into(),
            ));
        }
        let mut counts = vec![0usize; self.floors.len()];
        let mut cells = 0usize;
        for event in (0..events.len()).filter_map(|at| events.event(at)) {
            if light_of(event) < self.light {
                continue;
            }
            cells += 1;
            for ((count, floor), value) in counts.iter_mut().zip(&self.floors).zip(event) {
                *count += usize::from(floor.is_some_and(|floor| *value < floor));
            }
        }
        let mut detectors: Vec<(usize, f64)> = counts
            .iter()
            .enumerate()
            .filter(|(_, count)| **count >= self.options.min_events.max(1))
            .map(|(at, count)| (at, *count as f64 / cells as f64))
            .filter(|(_, share)| *share >= self.options.min_share)
            .collect();
        detectors.sort_by(|a, b| b.1.total_cmp(&a.1));
        Ok((!detectors.is_empty()).then_some(Low { detectors }))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// 1,000 events over two detectors where cells glow at 100 to 199 and
    /// 300 to 399, and one where they give off nothing but noise around 5.
    /// The first `low` events read `value` in the detector `at` instead.
    fn events(low: usize, at: usize, value: f64) -> UnstainedEvents {
        let mut columns = [
            (0..1_000)
                .map(|i| 100.0 + (i * 7 % 100) as f64)
                .collect::<Vec<f64>>(),
            (0..1_000).map(|i| 300.0 + (i * 13 % 100) as f64).collect(),
            (0..1_000).map(|i| (i * 31 % 41) as f64 - 15.0).collect(),
        ];
        columns[at][..low].fill(value);
        let mut events = UnstainedEvents::new(&["A", "B", "Dark"].map(str::to_owned)).unwrap();
        events
            .push(&columns.iter().map(Vec::as_slice).collect::<Vec<&[f64]>>())
            .unwrap();
        events
    }

    fn look(low: usize, at: usize, value: f64) -> Option<Low> {
        let unstained = events(0, 0, 0.0);
        let below = BelowZero::new(&unstained, BelowZeroOptions::default());
        below.look(&events(low, at, value)).unwrap()
    }

    #[test]
    fn cells_below_zero_where_all_cells_glow_are_reported() {
        assert_eq!(look(200, 0, -60.0).unwrap().detectors, [(0, 0.2)]);
        assert_eq!(look(0, 0, 0.0), None);
    }

    #[test]
    fn few_cells_a_little_below_zero_or_a_dark_detector_are_not() {
        assert_eq!(look(49, 0, -60.0), None);
        assert_eq!(look(200, 0, -30.0), None);
        assert_eq!(look(200, 2, -60.0), None);
    }

    #[test]
    fn debris_without_light_is_left_out() {
        // Low in one detector and dark in the others: not cells, so they
        // count neither as low nor among the rest.
        let unstained = events(0, 0, 0.0);
        let below = BelowZero::new(&unstained, BelowZeroOptions::default());
        let names = unstained.detectors().to_vec();
        let mut sample = UnstainedEvents::new(&names).unwrap();
        let columns = [vec![-60.0; 900], vec![5.0; 900], vec![0.0; 900]];
        sample
            .push(&columns.iter().map(Vec::as_slice).collect::<Vec<&[f64]>>())
            .unwrap();
        assert_eq!(below.look(&sample).unwrap(), None);
        let columns = [vec![-60.0; 100], vec![350.0; 100], vec![0.0; 100]];
        sample
            .push(&columns.iter().map(Vec::as_slice).collect::<Vec<&[f64]>>())
            .unwrap();
        assert_eq!(below.look(&sample).unwrap().unwrap().detectors, [(0, 1.0)]);
    }

    #[test]
    fn other_detectors_are_an_error() {
        let unstained = events(0, 0, 0.0);
        let below = BelowZero::new(&unstained, BelowZeroOptions::default());
        let other = UnstainedEvents::new(&["A".to_owned()]).unwrap();
        assert!(below.look(&other).is_err());
    }
}
