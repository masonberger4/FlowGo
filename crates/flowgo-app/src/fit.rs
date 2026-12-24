//! Axis scales fitted to the events they show.
//!
//! `scales.fit` takes the kind of scale that was picked (linear, log or
//! biexponential) and answers with the settings that show one parameter's
//! events well on it: where the axis starts and ends, and for a
//! biexponential axis how much of it the part around zero gets. Nothing is
//! stored. The interface sets the answer with `scales.set`, so a fitted
//! scale is undone, copied and saved like one that was typed in.
//!
//! The fit reads the events of one sample: all of them, or one population,
//! which the interface sets to the one its plot shows. Stray events do not
//! set the range: one event in a thousand may lie beyond each end.
//!
//! The settings stay within what FlowJo takes on the matching transform of
//! a workspace, and are ordinary ones there: a log axis covers whole decades
//! from a power of ten, and a biexponential axis has no extra negative
//! decades, two positive decades or more, and a width basis between -100
//! and -3.17. FlowJo's own table is built for a width basis from -1000 to
//! -3.16 and takes any other as -3.16.

use serde::Deserialize;

use crate::error::AppError;
use crate::gating::ScaleSpec;
use crate::plot::nice_step;
use crate::session::Session;

/// The share of the events that may lie beyond each end of a fitted axis.
const TAIL: f64 = 0.001;
/// The most values a fit looks at, taken at even steps through the events.
pub(crate) const VALUES: usize = 262_144;
/// How many samples of a plate set its default scatter axes.
pub(crate) const MATES: usize = 4;
/// How many samples of a plate set the default axes of its unmixed dyes.
/// They are taken from all over it, because the rows of a plate often hold
/// different cells, and some spread much more than others.
pub(crate) const SPREAD: usize = 8;
/// How wide the straight part of an unmixed dye's axis is, in standard
/// deviations of the cells around zero. From one deviation on, a bell of
/// values has one peak on the axis; a narrower part gives it two.
const STRAIGHT: f64 = 1.5;
/// The most times wider than the detector's own the straight part gets.
/// Beyond it dim cells would no longer be told from unstained ones.
const WIDER: f64 = 10.0;
/// The fewest values below zero that say how far cells spread around it.
const BELOW: usize = 50;
/// The share of the values that must lie below zero for the same.
const BELOW_SHARE: f64 = 0.02;
/// The most decades a fitted log axis covers.
const LOG_DECADES: f64 = 8.0;
/// The part of a fitted biexponential axis given to its linear part, the
/// values around zero. FlowJo's usual biexponential axis gives it 23%.
const LINEAR_PART: f64 = 0.25;
/// The room above the highest events on a biexponential axis, in decades.
const HEADROOM: f64 = 0.1;
/// The most decades between the linear part and the top of a fitted
/// biexponential axis. It applies to events that go nowhere near zero or
/// below it.
const BIEX_DECADES: f64 = 4.5;
/// The fewest positive decades of a fitted biexponential axis.
const BIEX_POS: f64 = 2.0;
/// The ends of a fitted width basis. FlowJo's table is built for 3.16 to
/// 1000 and takes any other as 3.16; the low end here stays clear of that
/// edge, and the high end is where the linear part is the whole axis.
const WIDTH_BASIS: (f64, f64) = (3.17, 100.0);

/// The kinds of scale that can be fitted to events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitKind {
    /// A linear axis.
    Linear,
    /// A logarithmic axis.
    Log,
    /// FlowJo's biexponential axis.
    Biex,
}

/// The arguments of `scales.fit`.
#[derive(Debug, Deserialize)]
pub struct FitArgs {
    /// The sample whose events the scale is fitted to.
    pub sample: u64,
    /// The parameter's position in the sample.
    pub parameter: usize,
    /// The kind of scale.
    #[serde(rename = "type")]
    pub kind: FitKind,
    /// The population whose events the scale is fitted to, or nothing for
    /// every event of the sample.
    #[serde(default)]
    pub population: Option<u64>,
}

impl Session {
    /// The settings of a scale of the asked kind that suit a parameter's
    /// values in a population of a sample. Nothing is stored.
    pub fn fit_scale(&self, arguments: &FitArgs) -> Result<ScaleSpec, AppError> {
        let sample = self.sampled(arguments.sample)?;
        let values = self.population_values(&sample, arguments.parameter, arguments.population, VALUES)?;
        fit(arguments.kind, values)
    }
}

/// The settings of a scale of `kind` that suit `values`.
///
/// It fails when there is nothing to fit to: no values, or for a log axis
/// no value above zero.
pub fn fit(kind: FitKind, mut values: Vec<f64>) -> Result<ScaleSpec, AppError> {
    values.retain(|value| value.is_finite());
    if values.is_empty() {
        return Err(AppError::invalid("There are no events to fit the axis to."));
    }
    values.sort_unstable_by(f64::total_cmp);
    match kind {
        FitKind::Linear => Ok(linear(&values)),
        FitKind::Log => log(&values),
        FitKind::Biex => Ok(biex(&values)),
    }
}

/// Which samples of a plate of `count` set the axes of its unmixed dyes:
/// up to [`SPREAD`] of them at even steps, the first and last included.
pub(crate) fn spread(count: usize) -> Vec<usize> {
    if count <= SPREAD {
        return (0..count).collect();
    }
    (0..SPREAD)
        .map(|at| (at * (count - 1) + (SPREAD - 1) / 2) / (SPREAD - 1))
        .collect()
}

/// Up to which value a biexponential axis is about straight: it is as
/// dense at zero as an inverse hyperbolic sine axis with this cofactor that
/// has the same decades. Nothing for another axis.
fn straight(spec: &ScaleSpec) -> Option<f64> {
    if !matches!(spec, ScaleSpec::Biex { .. }) {
        return None;
    }
    let scale = spec.scale().ok()?;
    let step = 1.0 / 256.0;
    let zero = scale.position(0.0);
    let at_zero = (scale.value_at(zero + step) - scale.value_at(zero - step)) / (2.0 * step);
    let decades = (scale.value_at(1.0) / scale.value_at(1.0 - step)).ln() / step;
    let straight = at_zero / decades;
    (straight.is_finite() && straight > 0.0).then_some(straight)
}

/// How wide the straight part of the axis of an unmixed dye should be for
/// these values, or zero when they do not say.
///
/// Unmixed values of cells without the dye lie around zero, half of them
/// below it, so the values below zero show how far they spread. Values far
/// below it belong to cells that another stain has driven off the
/// instrument's range, and are left out.
pub(crate) fn straight_part(declared: &ScaleSpec, values: &[f64]) -> f64 {
    let Some(own) = straight(declared) else {
        return 0.0;
    };
    let furthest = 3.0 * WIDER * own;
    let mut below: Vec<f64> = values
        .iter()
        .filter(|value| **value < 0.0 && **value > -furthest)
        .map(|value| -value)
        .collect();
    if below.len() < BELOW || (below.len() as f64) < BELOW_SHARE * values.len() as f64 {
        return 0.0;
    }
    below.sort_unstable_by(f64::total_cmp);
    // Of a bell around zero, 68% lie within one standard deviation.
    STRAIGHT * quantile(&below, 0.6827)
}

/// The biexponential axis `declared` with a straight part that reaches
/// `wanted`, and the same top and width basis. It is never narrower than
/// the declared one, and at most [`WIDER`] times as wide.
///
/// Fewer positive decades under the same top widen the straight part: one
/// decade less makes it ten times as wide.
pub(crate) fn around_zero(declared: &ScaleSpec, wanted: f64) -> ScaleSpec {
    let (
        Some(own),
        &ScaleSpec::Biex {
            pos,
            neg,
            width_basis,
            max_range,
        },
    ) = (straight(declared), declared)
    else {
        return *declared;
    };
    if wanted <= own {
        return *declared;
    }
    let fewer = (wanted / own).min(WIDER).log10();
    let fitted = ScaleSpec::Biex {
        pos: (((pos - fewer) * 100.0).round() / 100.0).max(BIEX_POS.min(pos)),
        neg,
        width_basis,
        max_range,
    };
    if fitted.scale().is_ok() { fitted } else { *declared }
}

/// The value that `share` of the sorted values lie below.
fn quantile(sorted: &[f64], share: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * share).round() as usize]
}

/// A linear axis around the events, with a little room at each end, that
/// starts and ends on round numbers.
///
/// Events that begin a short way above zero get an axis from zero, as
/// scatter and time are read; events far from zero get an axis of their
/// own range.
fn linear(sorted: &[f64]) -> ScaleSpec {
    let (low, high) = (quantile(sorted, TAIL), quantile(sorted, 1.0 - TAIL));
    let (mut min, mut max) = if low < high {
        let from_zero = low >= 0.0 && low <= high / 2.0;
        let to_zero = high <= 0.0 && high >= low / 2.0;
        let room = 0.03 * (high - low);
        (
            if from_zero { 0.0 } else { low - room },
            if to_zero { 0.0 } else { high + room },
        )
    } else {
        // Every event has the same value: it goes in the middle.
        let room = if low == 0.0 { 0.5 } else { low.abs() / 2.0 };
        (low - room, low + room)
    };
    let step = nice_step((max - min) / 40.0);
    min = (min / step).floor() * step;
    max = (max / step).ceil() * step;
    if !(min.is_finite() && max.is_finite() && min < max) {
        // Only numbers too large or too close for a step between them.
        (min, max) = (low.min(0.0), high.max(low.min(0.0) + 1.0));
    }
    ScaleSpec::Linear { min, max }
}

/// A log axis over the whole decades that hold the events above zero.
fn log(sorted: &[f64]) -> Result<ScaleSpec, AppError> {
    let positive = &sorted[sorted.partition_point(|value| *value <= 0.0)..];
    if positive.is_empty() {
        return Err(AppError::invalid(
            "A log axis shows values above zero, and none of these events has one.",
        ));
    }
    // The low end leaves more events out than the top: the values of a dim
    // population trail off towards zero over many decades.
    //
    // Events below zero are the spread of a population that sits on zero.
    // The values that far above zero belong to it too, and a log axis has
    // no place for it, so the axis starts where it ends.
    let noise = -quantile(sorted, TAIL);
    let (low, high) = (
        quantile(positive, 0.01).max(noise),
        quantile(positive, 1.0 - TAIL),
    );
    let top = high.log10().ceil();
    let bottom = low.log10().floor().min(top - 1.0).max(top - LOG_DECADES);
    Ok(ScaleSpec::Log {
        offset: 10f64.powi(bottom as i32),
        decades: top - bottom,
    })
}

/// `value` rounded away from zero to `digits` significant digits.
fn rounded_up(value: f64, digits: i32) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    let unit = 10f64.powi(value.abs().log10().floor() as i32 - digits + 1);
    let scaled = (value.abs() / unit).ceil() * unit;
    // Multiplying by a power of ten below one leaves digits behind.
    let tidy: f64 = format!("{scaled:.12e}").parse().unwrap_or(scaled);
    tidy.copysign(value)
}

/// A biexponential axis that ends just above the highest events and starts
/// just below the lowest, with its linear part over the values around zero.
///
/// The linear part is given a quarter of the axis. It reaches a little
/// past the lowest events when they are below zero, which keeps a
/// population that sits on zero in one piece. When every event is well
/// above zero it reaches half way up to them instead, so that the decades
/// with nothing in them do not take up the axis. Events that go about as
/// far below zero as above it get a wider linear part, up to all of the
/// axis.
///
/// The settings stay ordinary ones for FlowJo: no extra negative decades,
/// two positive decades or more, and a width basis from -3.17 to -100.
fn biex(sorted: &[f64]) -> ScaleSpec {
    let lowest = quantile(sorted, TAIL);
    let low = quantile(sorted, 0.01);
    let high = quantile(sorted, 1.0 - TAIL);

    let mut reach = (-1.2 * lowest).max(low / 2.0).max(0.0);
    let mut top = (high * 10f64.powf(HEADROOM)).max(reach);
    if top <= 0.0 {
        // Every event is zero.
        top = 1000.0;
    }
    let top = rounded_up(top, 2);
    reach = reach.max(top / 10f64.powf(BIEX_DECADES)).min(top);

    let spec = |pos: f64, basis: f64| ScaleSpec::Biex {
        pos,
        neg: 0.0,
        width_basis: -basis,
        max_range: top,
    };
    // Whether the axis with these settings starts at or below the reach.
    let reaches = |pos: f64, basis: f64| {
        spec(pos, basis)
            .scale()
            .is_ok_and(|scale| scale.value_at(0.0) <= -reach)
    };

    // The linear part takes `width / pos` of the axis and ends about
    // `pos - 1.5 width + width² / 2 pos` decades below the top, where the
    // width is the logarithm of the width basis. That gives the width
    // basis to start from; the rest is found on FlowJo's own table.
    let part = LINEAR_PART;
    let decades = (top / reach).log10() / (1.0 - 1.5 * part + part * part / 2.0);
    let mut basis = rounded_up(10f64.powf(part * decades), 3).clamp(WIDTH_BASIS.0, WIDTH_BASIS.1);
    let mut pos = BIEX_POS;
    if reaches(pos, basis) {
        // More positive decades bring the start of the axis nearer zero.
        let mut beyond = 12.0;
        for _ in 0..32 {
            let middle = (pos + beyond) / 2.0;
            if reaches(middle, basis) {
                pos = middle;
            } else {
                beyond = middle;
            }
        }
        pos = (pos * 100.0).floor() / 100.0;
    } else {
        // The events go nearly as far below zero as above it. With the
        // fewest positive decades, a wider linear part takes the start of
        // the axis further down, to the top's own distance from zero.
        let (mut short, mut enough) = (basis.log10(), WIDTH_BASIS.1.log10());
        for _ in 0..32 {
            let middle = (short + enough) / 2.0;
            if reaches(pos, 10f64.powf(middle)) {
                enough = middle;
            } else {
                short = middle;
            }
        }
        basis = rounded_up(10f64.powf(enough), 3).min(WIDTH_BASIS.1);
    }
    let fitted = spec(pos, basis);
    if fitted.scale().is_ok() {
        return fitted;
    }
    // FlowJo's usual shape under the same top.
    spec((top.log10() - 1.0).max(BIEX_POS), 10.0)
}

#[cfg(test)]
mod tests {
    use flowgo_gate::AxisSettings;

    use super::*;

    /// Values spread evenly from `from` to `to`.
    fn spread(from: f64, to: f64, count: usize) -> Vec<f64> {
        (0..count)
            .map(|i| from + (to - from) * i as f64 / (count - 1) as f64)
            .collect()
    }

    /// A bell of values around `middle`, the same every time.
    fn bell(middle: f64, sd: f64, count: usize) -> Vec<f64> {
        (0..count)
            .map(|i| {
                // The quantiles of a logistic curve of the same spread.
                let p = (i as f64 + 0.5) / count as f64;
                middle + sd * 0.5513 * (p / (1.0 - p)).ln()
            })
            .collect()
    }

    /// Where the middle 99.8% of the values start and end on the axis.
    fn shown(spec: &ScaleSpec, values: &[f64]) -> (f64, f64) {
        let mut sorted = values.to_vec();
        sorted.sort_unstable_by(f64::total_cmp);
        let scale = spec.scale().unwrap();
        (
            scale.position(quantile(&sorted, TAIL)),
            scale.position(quantile(&sorted, 1.0 - TAIL)),
        )
    }

    /// How deep the deepest dip between two peaks of the values is on the
    /// axis, as a share of the lower peak.
    fn dip(spec: &ScaleSpec, values: &[f64]) -> f64 {
        let scale = spec.scale().unwrap();
        let mut bins = vec![0.0f64; 64];
        for value in values {
            bins[(scale.position(*value) * 64.0).clamp(0.0, 63.0) as usize] += 1.0;
        }
        (1..63)
            .map(|at| {
                let left = bins[..at].iter().copied().fold(0.0, f64::max);
                let right = bins[at + 1..].iter().copied().fold(0.0, f64::max);
                let lower = left.min(right);
                // A few events beyond the rest are no peak.
                if lower < 0.01 * values.len() as f64 {
                    0.0
                } else {
                    1.0 - bins[at] / lower
                }
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn unmixed_cells_around_zero_stay_one_group() {
        let declared = ScaleSpec::default_for("B5 (575)-A", 2_147_483_648.0, Some("FACSDiscover A8"));
        let own = straight(&declared).unwrap();
        assert!((5.0e3..5.3e3).contains(&own), "{own}");

        let cells = bell(0.0, 2.0e4, 20_000);
        assert!(dip(&declared, &cells) > 0.2, "{}", dip(&declared, &cells));
        let mut all = cells.clone();
        // Cells that another stain has driven far below zero.
        all.extend(bell(-3.0e6, 2.0e5, 5_000));
        let wanted = straight_part(&declared, &all);
        let fitted = around_zero(&declared, wanted);
        let straight_now = straight(&fitted).unwrap();
        assert!(
            (straight_now / wanted - 1.0).abs() < 0.05,
            "{straight_now} for {wanted}"
        );
        assert!((2.0e4..4.0e4).contains(&straight_now), "{straight_now}");
        assert!(dip(&fitted, &cells) < 0.05, "{}", dip(&fitted, &cells));
        survives_a_workspace(&fitted);

        // Cells that spread little keep the detector's own axis, and so do
        // too few values and values that are all above zero.
        for values in [
            bell(0.0, 500.0, 20_000),
            bell(0.0, 2.0e4, 60),
            spread(1.0, 1.0e5, 1_000),
        ] {
            assert_eq!(
                around_zero(&declared, straight_part(&declared, &values)),
                declared
            );
        }
        // However far they spread, dim cells keep some room.
        let widest = around_zero(&declared, 1.0e9);
        let times = straight(&widest).unwrap() / own;
        assert!((9.5..10.5).contains(&times), "{times}");
        let linear = ScaleSpec::Linear { min: 0.0, max: 1.0 };
        assert_eq!(around_zero(&linear, 1.0e9), linear);
    }

    #[test]
    fn the_samples_that_set_an_axis_come_from_all_over_the_plate() {
        assert_eq!(super::spread(3), [0, 1, 2]);
        assert_eq!(super::spread(96), [0, 14, 27, 41, 54, 68, 81, 95]);
        assert!(super::spread(0).is_empty());
    }

    /// A fitted scale is written to a workspace and read back as itself.
    fn survives_a_workspace(spec: &ScaleSpec) {
        let settings = spec.scale().unwrap().settings();
        let written = settings.to_wsp();
        let attributes: Vec<(&str, &str)> = written
            .attributes
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let read = AxisSettings::from_wsp(written.element, &attributes).unwrap();
        assert_eq!(read, settings, "{spec:?}");
        assert_eq!(ScaleSpec::of(&read.scale().unwrap()).unwrap(), *spec);
    }

    #[test]
    fn a_linear_axis_holds_the_events_and_starts_at_zero_when_they_are_near_it() {
        // Scatter: debris near zero, cells up to 40 million, a channel
        // range of 2^31 that the axis no longer follows.
        let mut values = bell(2.5e7, 4.0e6, 20_000);
        values.extend(spread(1.0e5, 3.0e6, 2_000));
        let spec = fit(FitKind::Linear, values.clone()).unwrap();
        let ScaleSpec::Linear { min, max } = spec else {
            panic!("{spec:?}")
        };
        assert_eq!(min, 0.0);
        assert!((4.0e7..7.0e7).contains(&max), "{max}");
        assert_eq!(max % 1.0e6, 0.0, "a round number, not {max}");
        let (from, to) = shown(&spec, &values);
        assert!(from >= 0.0 && to <= 1.0 && to > 0.8, "{from} to {to}");
        survives_a_workspace(&spec);

        // Events below zero get an axis that goes below it.
        let spec = fit(FitKind::Linear, bell(1.0e6, 1.0e6, 20_000)).unwrap();
        let ScaleSpec::Linear { min, .. } = spec else {
            panic!("{spec:?}")
        };
        assert!(min < -1.0e6, "{min}");
        survives_a_workspace(&spec);

        // Events far from zero get their own range.
        let values = spread(900.0, 1000.0, 5_000);
        let spec = fit(FitKind::Linear, values.clone()).unwrap();
        assert_eq!(
            spec,
            ScaleSpec::Linear {
                min: 895.0,
                max: 1005.0
            }
        );
        let (from, to) = shown(&spec, &values);
        assert!(from > 0.0 && from < 0.1 && to > 0.9 && to < 1.0, "{from} to {to}");
    }

    #[test]
    fn a_linear_axis_is_found_for_events_of_one_value() {
        assert_eq!(
            fit(FitKind::Linear, vec![0.0; 10]).unwrap(),
            ScaleSpec::Linear { min: -0.5, max: 0.5 }
        );
        assert_eq!(
            fit(FitKind::Linear, vec![200.0; 10]).unwrap(),
            ScaleSpec::Linear {
                min: 100.0,
                max: 300.0
            }
        );
        assert_eq!(
            fit(FitKind::Linear, vec![-200.0]).unwrap(),
            ScaleSpec::Linear {
                min: -300.0,
                max: -100.0
            }
        );
        // What is not a number is not an event to fit to.
        assert_eq!(
            fit(FitKind::Linear, vec![f64::NAN, 200.0, f64::INFINITY]).unwrap(),
            ScaleSpec::Linear {
                min: 100.0,
                max: 300.0
            }
        );
    }

    #[test]
    fn a_log_axis_covers_the_whole_decades_of_the_events_above_zero() {
        // Heights between about 150 and 4,000 on an axis that was 1 to 100K.
        let values: Vec<f64> = bell(2.85, 0.2, 20_000)
            .into_iter()
            .map(|v| 10f64.powf(v))
            .collect();
        let spec = fit(FitKind::Log, values.clone()).unwrap();
        assert_eq!(
            spec,
            ScaleSpec::Log {
                offset: 100.0,
                decades: 2.0
            }
        );
        survives_a_workspace(&spec);

        // Events at or below zero do not count, and a few near zero do not
        // add decades.
        let mut mixed = values.clone();
        mixed.extend(spread(-500.0, 0.0, 5_000));
        mixed.extend([0.001, 0.002, 0.5]);
        assert_eq!(fit(FitKind::Log, mixed).unwrap(), spec);

        // A population on zero has no place on a log axis: the axis starts
        // where its spread ends, not decades below.
        let mut stained = bell(0.0, 30.0, 20_000);
        stained.extend(bell(4.0, 0.2, 20_000).into_iter().map(|v| 10f64.powf(v)));
        assert_eq!(
            fit(FitKind::Log, stained).unwrap(),
            ScaleSpec::Log {
                offset: 100.0,
                decades: 3.0
            }
        );

        // Values below one are fitted the same way.
        assert_eq!(
            fit(FitKind::Log, spread(0.002, 0.08, 1_000)).unwrap(),
            ScaleSpec::Log {
                offset: 0.001,
                decades: 2.0
            }
        );
        // One value still gets a decade, and a very long tail not more than eight.
        assert_eq!(
            fit(FitKind::Log, vec![1000.0; 5]).unwrap(),
            ScaleSpec::Log {
                offset: 100.0,
                decades: 1.0
            }
        );
        let long: Vec<f64> = spread(-12.0, 5.0, 1_000)
            .into_iter()
            .map(|v| 10f64.powf(v))
            .collect();
        assert_eq!(
            fit(FitKind::Log, long).unwrap(),
            ScaleSpec::Log {
                offset: 0.001,
                decades: 8.0
            }
        );
    }

    #[test]
    fn a_log_axis_needs_an_event_above_zero() {
        let error = fit(FitKind::Log, vec![-5.0, 0.0]).unwrap_err();
        assert_eq!(error.code, "invalid");
        assert_eq!(fit(FitKind::Biex, Vec::new()).unwrap_err().code, "invalid");
        assert_eq!(fit(FitKind::Linear, vec![f64::NAN]).unwrap_err().code, "invalid");
    }

    /// The parts of a fitted biexponential axis.
    fn biex_of(values: &[f64]) -> (ScaleSpec, f64, f64, f64, f64) {
        let spec = fit(FitKind::Biex, values.to_vec()).unwrap();
        let ScaleSpec::Biex {
            pos,
            neg,
            width_basis,
            max_range,
        } = spec
        else {
            panic!("{spec:?}")
        };
        // Settings FlowJo's own table is built for, and ordinary ones there.
        assert!((-100.0..=-WIDTH_BASIS.0).contains(&width_basis), "{spec:?}");
        assert!((BIEX_POS..=7.0).contains(&pos) && neg == 0.0, "{spec:?}");
        survives_a_workspace(&spec);
        (spec, pos, neg, width_basis, max_range)
    }

    #[test]
    fn a_biexponential_axis_keeps_a_population_on_zero_in_its_linear_part() {
        // An unstained population on zero and a stained one near 30,000,
        // on a detector whose range is 2^31.
        let mut values = bell(0.0, 120.0, 20_000);
        values.extend(bell(4.5, 0.15, 20_000).into_iter().map(|v| 10f64.powf(v)));
        let (spec, pos, neg, _, top) = biex_of(&values);
        assert_eq!(neg, 0.0);
        assert!((1.0e5..4.0e5).contains(&top), "{top}");
        assert!((3.0..5.0).contains(&pos), "{pos}");
        let scale = spec.scale().unwrap();
        let (from, to) = shown(&spec, &values);
        assert!(
            (0.0..0.05).contains(&from),
            "the lowest events start the axis, not {from}"
        );
        assert!((0.93..1.0).contains(&to), "the highest events end it, not {to}");
        // The population on zero is spread over a quarter of the axis.
        let zero = scale.position(0.0);
        assert!((0.10..0.15).contains(&zero), "{zero}");
        let low_end = scale.value_at(0.0);
        assert!((-1500.0..-500.0).contains(&low_end), "{low_end}");
    }

    #[test]
    fn a_biexponential_axis_skips_the_empty_decades_under_events_far_from_zero() {
        // One population between 10,000 and 300,000, nothing near zero.
        let values: Vec<f64> = bell(4.7, 0.2, 20_000)
            .into_iter()
            .map(|v| 10f64.powf(v))
            .collect();
        let (spec, pos, neg, _, top) = biex_of(&values);
        assert_eq!(neg, 0.0);
        assert!(pos < 3.5, "{pos}");
        assert!((2.0e5..6.0e5).contains(&top), "{top}");
        let (from, to) = shown(&spec, &values);
        assert!(
            to - from > 0.5,
            "the events take more than half the axis, not {from} to {to}"
        );
        let zero = spec.scale().unwrap().position(0.0);
        assert!((0.05..0.2).contains(&zero), "zero stays on the axis, at {zero}");

        // FlowJo's usual axis for that detector gives the same events less.
        let usual = ScaleSpec::Biex {
            pos: 5.0,
            neg: 0.0,
            width_basis: -100.0,
            max_range: 9_999_999.999_999_998,
        };
        let (usual_from, usual_to) = shown(&usual, &values);
        assert!(usual_to - usual_from < 0.6 * (to - from));
    }

    #[test]
    fn a_biexponential_axis_is_found_for_awkward_events() {
        // As far below zero as above it.
        let values = bell(0.0, 5000.0, 20_000);
        let (spec, _, neg, _, top) = biex_of(&values);
        let (from, to) = shown(&spec, &values);
        assert!(
            from >= 0.0 && to <= 1.0,
            "{from} to {to}, extra negative decades {neg}, top {top}"
        );
        let zero = spec.scale().unwrap().position(0.0);
        assert!(
            (0.4..=0.5).contains(&zero),
            "zero is near the middle, not at {zero}"
        );
        // Only below zero.
        let values = spread(-9000.0, -10.0, 5_000);
        let (spec, ..) = biex_of(&values);
        let (from, to) = shown(&spec, &values);
        assert!(from >= 0.0 && to <= 1.0, "{from} to {to}");
        // All zero, one value, tiny values, huge values.
        biex_of(&[0.0; 4]);
        biex_of(&[5.0]);
        biex_of(&spread(1.0e-9, 1.0e-6, 100));
        let (spec, ..) = biex_of(&spread(-1.0e12, 1.0e15, 1_000));
        let (from, to) = shown(&spec, &spread(-1.0e12, 1.0e15, 1_000));
        assert!(from >= 0.0 && to <= 1.0, "{from} to {to}");
    }

    #[test]
    fn numbers_are_rounded_away_from_zero() {
        assert_eq!(rounded_up(337_612.0, 2), 340_000.0);
        assert_eq!(rounded_up(340_000.0, 2), 340_000.0);
        assert_eq!(rounded_up(12.31, 3), 12.4);
        assert_eq!(rounded_up(0.0123, 2), 0.013);
        assert_eq!(rounded_up(-41.0, 1), -50.0);
        assert_eq!(rounded_up(0.0, 2), 0.0);
    }
}
