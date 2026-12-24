//! Tells doublets from single cells on the scatter area and the width or the
//! height of the same pulse, for the "Single Cells" gate.
//!
//! Two cells that pass the laser together give twice the area of one, and a
//! longer pulse. Where they are many, or the cells differ in size, there is
//! no gap between them and the single cells: they are the far end of one
//! cluster, and an outline of that cluster takes them in. So an event is
//! taken for a doublet when it is both larger and longer than the usual cell
//! by enough. A large single cell is longer too, but less so: with twice the
//! volume a sphere is 1.26 times as wide.

use crate::auto::{Pulse, smooth};

/// Doublets have more than this many times the area of the usual cell.
const AREA: f64 = 1.5;
/// And a pulse longer than this many times the usual one,
const LONGER: f64 = 1.3;
/// and longer than it by this many standard deviations of the usual cells.
const DEVIATIONS: f64 = 2.5;
/// Steps of the histograms, and how many medians they reach.
const BINS: usize = 512;
const MEDIANS: f64 = 4.0;
/// The smoothing of the histograms, in steps.
const SIGMA: f64 = 8.0;

/// From which area and pulse length on an event is taken for a doublet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoubletLimit {
    /// The area above which it may be one.
    pub area: f64,
    /// The width, or the area per height, above which it is one.
    pub length: f64,
    /// What the length of the pulse was taken from.
    pub pulse: Pulse,
}

impl Pulse {
    /// The length of a pulse with this area and this width or height.
    fn length(self, area: f64, y: f64) -> f64 {
        match self {
            Pulse::Width => y,
            Pulse::Height => area / y,
        }
    }
}

impl DoubletLimit {
    /// The limit for the cells with these areas and widths or heights.
    pub(crate) fn of(pulse: Pulse, events: &[(f64, f64)]) -> Option<DoubletLimit> {
        let usable = |v: &f64| *v > 0.0 && v.is_finite();
        let (area, _) = peak(events.iter().map(|(area, _)| *area).filter(usable).collect())?;
        let lengths = events.iter().map(|&(area, y)| pulse.length(area, y));
        let (length, deviation) = peak(lengths.filter(usable).collect())?;
        Some(DoubletLimit {
            area: AREA * area,
            length: (LONGER * length).max(length + DEVIATIONS * deviation),
            pulse,
        })
    }

    /// Whether an event with this area and this width or height is taken for
    /// a doublet.
    pub(crate) fn takes(&self, area: f64, y: f64) -> bool {
        area > self.area && self.pulse.length(area, y) > self.length
    }
}

/// The densest value and the standard deviation below it, where there are no
/// doublets.
fn peak(mut values: Vec<f64>) -> Option<(f64, f64)> {
    if values.is_empty() {
        return None;
    }
    let half = values.len() / 2;
    let step = MEDIANS * *values.select_nth_unstable_by(half, f64::total_cmp).1 / BINS as f64;
    let mut counts = vec![0.0; BINS];
    for value in values {
        if let Some(count) = counts.get_mut((value / step) as usize) {
            *count += 1.0;
        }
    }
    let density = smooth(&counts, SIGMA);
    let top = (0..BINS).max_by(|&a, &b| density[a].total_cmp(&density[b]))?;
    let below = (0..top)
        .rev()
        .find(|&bin| density[bin] <= density[top] / 2.0)
        .unwrap_or(0);
    // Half the height of a normal curve is 1.1774 deviations from its middle.
    let spread = ((top - below) as f64 / 1.1774).powi(2) - SIGMA * SIGMA;
    Some(((top as f64 + 0.5) * step, spread.max(0.0).sqrt() * step))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Single cells of a usual area and length with a normal spread, and
    /// doublets of twice the area.
    fn events(doublets: usize, longer: f64, pulse: Pulse) -> Vec<(f64, f64)> {
        let spread = |i: usize, n: usize| {
            // Even steps through a normal curve, near enough.
            let p = (i as f64 + 0.5) / n as f64;
            (p / (1.0 - p)).ln() / 1.7
        };
        let event = |area: f64, length: f64| match pulse {
            Pulse::Width => (area, length),
            Pulse::Height => (area, area / length),
        };
        let mut events = Vec::new();
        for i in 0..4_000 {
            // Two spreads that do not move together.
            let (a, b) = (spread(i, 4_000), spread((i * 1_237) % 4_000, 4_000));
            events.push(event(1e6 * (1.0 + 0.2 * a), 400.0 * (1.0 + 0.1 * b)));
        }
        for i in 0..doublets {
            let (a, b) = (
                spread(i, doublets),
                spread((i * 1_237) % doublets.max(1), doublets),
            );
            events.push(event(2e6 * (1.0 + 0.1 * a), longer * 400.0 * (1.0 + 0.05 * b)));
        }
        events
    }

    #[test]
    fn doublets_are_larger_and_longer_than_the_usual_cell() {
        for pulse in [Pulse::Width, Pulse::Height] {
            let all = events(800, 1.6, pulse);
            let limit = DoubletLimit::of(pulse, &all).unwrap();
            assert!((limit.area / 1.5e6 - 1.0).abs() < 0.1, "{limit:?}");
            assert!((limit.length / 520.0 - 1.0).abs() < 0.1, "{limit:?}");
            let taken = |events: &[(f64, f64)]| events.iter().filter(|(a, y)| limit.takes(*a, *y)).count();
            assert!(taken(&all[..4_000]) < 10, "{limit:?}");
            assert!(taken(&all[4_000..]) > 750, "{limit:?}");
        }
    }

    #[test]
    fn large_single_cells_are_no_doublets() {
        // Twice the volume is 1.26 times the width.
        let all = events(800, 1.2, Pulse::Width);
        let limit = DoubletLimit::of(Pulse::Width, &all).unwrap();
        let taken = all[4_000..].iter().filter(|(a, y)| limit.takes(*a, *y)).count();
        assert!(taken < 80, "{taken} {limit:?}");
    }

    #[test]
    fn no_events_give_no_limit() {
        assert_eq!(DoubletLimit::of(Pulse::Width, &[]), None);
        assert_eq!(
            DoubletLimit::of(Pulse::Height, &[(-1.0, 0.0), (f64::NAN, 1.0)]),
            None
        );
    }
}
