//! Where cells count as positive for a stain: past what nearly all cells of
//! a control reach.
//!
//! [`control_cut`] reads one percentile off the control's values and says
//! when that is a doubtful place to begin a gate: when only a handful of the
//! control's cells decide it, when a bright tail of the control decides it,
//! or when it lies so high that hardly any cell can be brighter.

use crate::error::GateError;
use crate::scale::{Binner, FLOWJO_RESOLUTION, NO_BIN, Scale};
use crate::stats::{ROBUST_LOW, Ranked, ranked};

/// Fewer of the control's cells than this above the cut make it uncertain.
const FEW_ABOVE: f64 = 5.0;
/// How many of the control's lower spreads above its median its main group
/// can reach. A normal distribution has its 99th percentile at 2.3, and
/// controls without a bright tail were seen up to about 7.
const REACH: f64 = 8.0;
/// A cut above this share of the axis's largest value leaves cells no room
/// to be brighter: on a logarithmic axis, half a decade.
const TOP: f64 = 1.0 / 3.0;

/// Why a cut read off a control is worth a look.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum ControlCheck {
    /// The control has fewer cells than `under`, so fewer than `above` of
    /// them decide the cut.
    Few {
        /// The number of cells it should have.
        under: u64,
        /// The cells that would then lie above the cut.
        above: u64,
    },
    /// The control has a tail far above its main group, and the cut lies
    /// in it.
    Tail {
        /// Percent of its cells in the tail.
        percent: f64,
    },
    /// The control is itself so bright that the cut lies at the top of the
    /// axis.
    Top,
}

/// The value above which cells count as positive.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlCut {
    /// The percentile of the control the cut is.
    pub at: Ranked,
    /// The control's median.
    pub median: f64,
    /// Why the cut is worth a look, when it is.
    pub checks: Vec<ControlCheck>,
}

/// The fewest cells a control needs for one of them to lie above a
/// percentile.
pub fn control_needs(percentile: f64) -> u64 {
    needed(percentile, 1.0)
}

fn needed(percentile: f64, above: f64) -> u64 {
    // 100 − 99.9 is a little over 0.1, so take off what rounding adds.
    (above * 100.0 / (100.0 - percentile) - 1e-6).ceil() as u64
}

/// The cut at a percentile of a control's values, which are put in order.
/// `top` is the largest value of the axis. None when the control has too few
/// values for one of them to lie above it, or the percentile is not one from
/// 50 to below 100.
pub fn control_cut(values: &mut Vec<f64>, percentile: f64, top: Option<f64>) -> Option<ControlCut> {
    if !(50.0..100.0).contains(&percentile) {
        return None;
    }
    values.retain(|value| !value.is_nan());
    if (values.len() as u64) < control_needs(percentile) {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    let at = ranked(values, percentile)?;
    let median = ranked(values, 50.0)?.value;
    let spread = median - ranked(values, ROBUST_LOW)?.value;
    let mut checks = Vec::new();
    let under = needed(percentile, FEW_ABOVE);
    if (values.len() as u64) < under {
        checks.push(ControlCheck::Few {
            under,
            above: FEW_ABOVE as u64,
        });
    }
    let reach = median + REACH * spread;
    if spread > 0.0 && at.value > reach {
        let tail = values.len() - values.partition_point(|value| *value <= reach);
        checks.push(ControlCheck::Tail {
            percent: 100.0 * tail as f64 / values.len() as f64,
        });
    } else if top.is_some_and(|top| top > 0.0 && at.value > TOP * top) {
        checks.push(ControlCheck::Top);
    }
    Some(ControlCut { at, median, checks })
}

/// How many values a range gate from `cut` up holds on an axis. The gate
/// counts by bins, so values a little below the cut can be in it.
pub fn count_from(scale: &Scale, values: &[f64], cut: f64) -> Result<u64, GateError> {
    let binner = Binner::new(scale, FLOWJO_RESOLUTION)?;
    let first = binner.vertex_bin(cut)?;
    let inside = values.iter().filter(|value| {
        let bin = binner.event_bin(**value);
        bin != NO_BIN && i64::from(bin) >= first
    });
    Ok(inside.count() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` values at the quantiles of a logistic distribution, which is
    /// close to a normal one in its middle and has longer tails.
    fn bell(n: usize, middle: f64, width: f64) -> Vec<f64> {
        (0..n)
            .map(|i| (i as f64 + 0.5) / n as f64)
            .map(|p| middle + width * (p / (1.0 - p)).ln())
            .collect()
    }

    #[test]
    fn a_plain_control_is_cut_at_its_percentile() {
        let mut values = bell(2_000, 1_000.0, 300.0);
        values.reverse();
        let cut = control_cut(&mut values, 99.0, Some(1e7)).unwrap();
        assert!(cut.checks.is_empty(), "{:?}", cut.checks);
        assert_eq!(cut.at.events, 2_000);
        assert_eq!(values.iter().filter(|v| **v > cut.at.value).count(), 20);
        assert!((cut.median - 1_000.0).abs() < 1.0);
    }

    #[test]
    fn a_bright_tail_is_told_with_its_share() {
        let mut values = bell(950, 1_000.0, 300.0);
        values.extend(bell(50, 80_000.0, 2_000.0));
        let cut = control_cut(&mut values, 99.0, Some(1e7)).unwrap();
        let [ControlCheck::Tail { percent }] = cut.checks[..] else {
            panic!("{:?}", cut.checks);
        };
        assert!((percent - 5.0).abs() < 1e-9);
        // Under one percent of bright cells does not reach the cut.
        let mut values = bell(995, 1_000.0, 300.0);
        values.extend(bell(5, 80_000.0, 2_000.0));
        assert!(control_cut(&mut values, 99.0, None).unwrap().checks.is_empty());
    }

    #[test]
    fn a_bright_control_is_told_by_the_axis() {
        let mut values = bell(2_000, 5e6, 5e5);
        let cut = control_cut(&mut values, 99.0, Some(1e7)).unwrap();
        assert_eq!(cut.checks, [ControlCheck::Top]);
        assert!(control_cut(&mut values, 99.0, None).unwrap().checks.is_empty());
    }

    #[test]
    fn few_cells_are_told_or_refused() {
        assert_eq!(control_needs(99.0), 100);
        assert_eq!(control_needs(99.9), 1_000);
        assert_eq!(control_needs(95.0), 20);
        assert!(control_cut(&mut bell(99, 0.0, 1.0), 99.0, None).is_none());
        let cut = control_cut(&mut bell(100, 0.0, 1.0), 99.0, None).unwrap();
        assert_eq!(cut.checks, [ControlCheck::Few { under: 500, above: 5 }]);
        let mut unreadable = bell(120, 0.0, 1.0);
        unreadable.extend([f64::NAN; 400]);
        assert_eq!(control_cut(&mut unreadable, 99.0, None).unwrap().at.events, 120);
        for percentile in [f64::NAN, 100.0, 0.0] {
            assert!(control_cut(&mut bell(1_000, 0.0, 1.0), percentile, None).is_none());
        }
    }

    #[test]
    fn the_count_is_that_of_the_gate() {
        // One bin for each whole number.
        let scale = Scale::linear(0.0, 256.0).unwrap();
        let values: Vec<f64> = (0..200).map(f64::from).collect();
        assert_eq!(count_from(&scale, &values, 100.0).unwrap(), 100);
        assert_eq!(count_from(&scale, &values, 100.7).unwrap(), 99);
    }
}
