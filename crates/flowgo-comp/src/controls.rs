//! Building a matrix from single-stain controls.
//!
//! A single-stain control is a sample that carries one stain only. Its
//! stained events show what that stain looks like in every detector, and its
//! unstained events show what the particle looks like on its own. The
//! difference of the two, detector by detector, is the stain's signature.
//!
//! The work is split in two so that the arithmetic can be checked without
//! any files:
//!
//! 1. [`medians`] reduces a population to one number per detector.
//!    [`split_stained`] finds the stained and unstained events of a control
//!    when no gates were drawn.
//! 2. [`build_compensation`] and [`build_spectral`] turn those numbers into
//!    a [`SpilloverMatrix`].
//!
//! # Cells or beads
//!
//! With beads, the unstained events are the blank beads. With cells, they
//! are unstained cells of the same kind, so the cells' own glow
//! (autofluorescence) is in both populations and drops out of the
//! difference: the signature is the stain's alone. For spectral unmixing
//! the glow itself can then be given its own row, built from the unstained
//! cells with [`Autofluorescence`], and is fitted and removed event by
//! event.
//!
//! # What is and is not FlowJo's method
//!
//! FlowJo does not publish how its compensation wizard computes a matrix.
//! The method here is the common one: medians of the two populations, their
//! difference, scaled so that the stain's own detector is 1. Matrices built
//! here are therefore not promised to equal FlowJo's digit for digit. A
//! matrix FlowJo built is read with [`crate::flowjo::read_matrices`] and
//! applied as it is.

use flowgo_cache::{Column, Values};

use crate::error::CompError;
use crate::mask::EventMask;
use crate::matrix::{Output, SpilloverMatrix};

/// What one single-stain control measured.
#[derive(Clone, Debug, PartialEq)]
pub struct StainControl {
    /// What the control is stained with, such as "PE".
    pub label: String,
    /// The detector that measures this stain, as a position in the list of
    /// detectors. `None` picks the detector where the stain is brightest
    /// among those no other stain has taken.
    pub primary: Option<usize>,
    /// The median of the stained events in every detector.
    pub positive: Vec<f64>,
    /// The median of the unstained events in every detector: the control's
    /// own unstained events, or those of an unstained sample used for all
    /// controls.
    pub negative: Vec<f64>,
}

/// The glow of unstained cells, to be unmixed as a signal of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Autofluorescence {
    /// The name of the result, such as "Autofluorescence".
    pub label: String,
    /// The median of the unstained cells in every detector.
    pub signal: Vec<f64>,
}

/// Choices in building a matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildOptions {
    /// Replace coefficients below zero by zero. A stain cannot take light
    /// away from a detector, so a negative coefficient is noise in the
    /// medians. Default true.
    pub clamp_negative: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions { clamp_negative: true }
    }
}

/// The median of `values`, which are reordered. With an even number of
/// values it is the mean of the two in the middle. `None` when there are no
/// values.
pub fn median(values: &mut [f64]) -> Option<f64> {
    let (count, middle) = (values.len(), values.len() / 2);
    if count == 0 {
        return None;
    }
    let (below, upper, _) = values.select_nth_unstable_by(middle, f64::total_cmp);
    let upper = *upper;
    if count % 2 == 1 {
        return Some(upper);
    }
    let lower = below.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Some((lower + upper) / 2.0)
}

/// The values of `column` for the events `mask` selects, or for all events.
/// Values that are not numbers are left out.
fn selected(column: &Column, mask: Option<&EventMask>) -> Result<Vec<f64>, CompError> {
    if let Some(mask) = mask {
        if mask.len() != column.len() {
            return Err(CompError::Invalid(format!(
                "a selection over {} events was used on a column of {}",
                mask.len(),
                column.len()
            )));
        }
    }
    let mut values = Vec::with_capacity(mask.map_or(column.len(), EventMask::count) as usize);
    for window in column.windows() {
        let window = window?;
        let first = window.first_event();
        let mut keep = |at: usize, value: f64| {
            if !value.is_nan() && mask.is_none_or(|m| m.contains(first + at as u64)) {
                values.push(value);
            }
        };
        match window.values() {
            Values::F32(narrow) => narrow
                .iter()
                .enumerate()
                .for_each(|(at, v)| keep(at, f64::from(*v))),
            Values::F64(wide) => wide.iter().enumerate().for_each(|(at, v)| keep(at, *v)),
        }
    }
    Ok(values)
}

/// The median of each of `columns` over the events `mask` selects, or over
/// all events without a mask.
///
/// One column of the selected events is in memory at a time, as 64-bit
/// floats.
pub fn medians(columns: &[Column], mask: Option<&EventMask>) -> Result<Vec<f64>, CompError> {
    columns
        .iter()
        .map(|column| {
            median(&mut selected(column, mask)?)
                .ok_or_else(|| CompError::Invalid("a population with no events has no median".into()))
        })
        .collect()
}

/// The stained and unstained events of a control, told apart on one
/// detector.
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    /// Events above this value count as stained.
    pub threshold: f64,
    /// The stained events.
    pub positive: EventMask,
    /// The unstained events.
    pub negative: EventMask,
}

/// The value that best separates the dim from the bright among `values`:
/// Otsu's threshold on a compressed scale (the inverse hyperbolic sine, which
/// is linear around zero and logarithmic above).
///
/// `None` when the values do not differ. The split is only meaningful when
/// there really are two groups, so show it to the user before relying on it.
pub fn threshold_between_groups(values: &[f64]) -> Option<f64> {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.len() < 2 {
        return None;
    }
    sorted.sort_unstable_by(f64::total_cmp);
    let at = |fraction: f64| sorted[((sorted.len() - 1) as f64 * fraction).round() as usize];
    // The spread of the dim end sets where the scale turns from linear to
    // logarithmic.
    // It is kept above a millionth of the whole range, so that the scaled
    // values stay finite.
    let floor = (at(1.0) - at(0.0)) * 1e-6;
    let cofactor = (at(0.25) - at(0.05)).abs().max(at(0.05).abs()).max(floor);
    if cofactor <= 0.0 {
        return None;
    }
    let scale = |v: f64| (v / cofactor).asinh();
    // The outermost thousandth on each side is clipped, so that single
    // outliers do not stretch the histogram.
    let (low, high) = (scale(at(0.001)), scale(at(0.999)));
    if !low.is_finite() || !high.is_finite() || high <= low {
        return None;
    }
    const BINS: usize = 256;
    let mut histogram = [0u64; BINS];
    for value in &sorted {
        let bin = ((scale(*value) - low) / (high - low) * BINS as f64).floor();
        histogram[(bin.max(0.0) as usize).min(BINS - 1)] += 1;
    }
    let total = sorted.len() as f64;
    let sum_all: f64 = histogram
        .iter()
        .enumerate()
        .map(|(bin, n)| bin as f64 * *n as f64)
        .sum();
    let (mut count_low, mut sum_low) = (0.0, 0.0);
    let mut best: Option<(f64, usize)> = None;
    for (bin, n) in histogram.iter().enumerate().take(BINS - 1) {
        count_low += *n as f64;
        sum_low += bin as f64 * *n as f64;
        let count_high = total - count_low;
        if count_low == 0.0 || count_high == 0.0 {
            continue;
        }
        let gap = sum_low / count_low - (sum_all - sum_low) / count_high;
        let between = count_low * count_high * gap * gap;
        if best.is_none_or(|(most, _)| between > most) {
            best = Some((between, bin));
        }
    }
    let (_, bin) = best?;
    let edge = low + (bin + 1) as f64 / BINS as f64 * (high - low);
    Some(edge.sinh() * cofactor)
}

/// Finds the stained and unstained events of a control on `column`, the
/// detector that measures its stain, among the events `mask` selects.
///
/// This is a starting point for controls nobody has gated. See
/// [`threshold_between_groups`].
pub fn split_stained(column: &Column, mask: Option<&EventMask>) -> Result<Split, CompError> {
    let values = selected(column, mask)?;
    let threshold = threshold_between_groups(&values)
        .ok_or_else(|| CompError::Invalid("the control's events do not differ on this detector".into()))?;
    let mut positive = EventMask::none(column.len());
    let mut negative = EventMask::none(column.len());
    for window in column.windows() {
        let window = window?;
        let first = window.first_event();
        for (at, value) in window.values().iter().enumerate() {
            let event = first + at as u64;
            if value.is_nan() || !mask.is_none_or(|m| m.contains(event)) {
                continue;
            }
            if value > threshold {
                positive.set(event, true);
            } else {
                negative.set(event, true);
            }
        }
    }
    Ok(Split {
        threshold,
        positive,
        negative,
    })
}

/// Checks the controls against the detector list and gives every stain its
/// detector: the one it names, or else the brightest that is still free.
fn primaries(detectors: usize, stains: &[StainControl]) -> Result<Vec<usize>, CompError> {
    if stains.is_empty() {
        return Err(CompError::Invalid("a matrix needs at least one control".into()));
    }
    let mut taken = vec![false; detectors];
    let mut assigned: Vec<Option<usize>> = vec![None; stains.len()];
    for (at, stain) in stains.iter().enumerate() {
        if stain.positive.len() != detectors || stain.negative.len() != detectors {
            return Err(CompError::Invalid(format!(
                "control {:?} does not have one median per detector",
                stain.label
            )));
        }
        if stain
            .positive
            .iter()
            .chain(&stain.negative)
            .any(|v| !v.is_finite())
        {
            return Err(CompError::Invalid(format!(
                "control {:?} has a median that is not a number",
                stain.label
            )));
        }
        if let Some(primary) = stain.primary {
            if primary >= detectors || taken[primary] {
                return Err(CompError::Invalid(format!(
                    "control {:?} names a detector that does not exist or that another control has taken",
                    stain.label
                )));
            }
            taken[primary] = true;
            assigned[at] = Some(primary);
        }
    }
    for (at, stain) in stains.iter().enumerate() {
        let primary = match assigned[at] {
            Some(primary) => primary,
            None => (0..detectors)
                .filter(|j| !taken[*j])
                .max_by(|x, y| signal(stain, *x).total_cmp(&signal(stain, *y)))
                .ok_or_else(|| CompError::Invalid("there are more controls than detectors".into()))?,
        };
        if signal(stain, primary) <= 0.0 {
            return Err(CompError::Invalid(format!(
                "control {:?} is no brighter than its unstained events in its detector",
                stain.label
            )));
        }
        taken[primary] = true;
        assigned[at] = Some(primary);
    }
    Ok(assigned.into_iter().flatten().collect())
}

/// How much brighter the stained events are than the unstained ones.
fn signal(stain: &StainControl, detector: usize) -> f64 {
    stain.positive[detector] - stain.negative[detector]
}

fn clamp(value: f64, options: BuildOptions) -> f64 {
    if options.clamp_negative && value < 0.0 {
        0.0
    } else {
        value
    }
}

/// Builds a compensation matrix from single-stain controls.
///
/// `detectors` names every detector the medians were taken in. The matrix
/// covers the detectors the stains are assigned to, one per stain, in the
/// order of `stains`. Coefficient `i, j` is the signal of stain `i` in the
/// detector of stain `j`, as a fraction of its signal in its own detector.
pub fn build_compensation(
    name: &str,
    detectors: &[String],
    stains: &[StainControl],
    options: BuildOptions,
) -> Result<SpilloverMatrix, CompError> {
    let primaries = primaries(detectors.len(), stains)?;
    let n = stains.len();
    let mut values = vec![0.0; n * n];
    for (i, stain) in stains.iter().enumerate() {
        let own = signal(stain, primaries[i]);
        for (j, detector) in primaries.iter().enumerate() {
            values[i * n + j] = if i == j {
                1.0
            } else {
                clamp(signal(stain, *detector) / own, options)
            };
        }
    }
    let outputs = stains
        .iter()
        .zip(&primaries)
        .map(|(stain, primary)| Output::labelled(detectors[*primary].clone(), stain.label.clone()))
        .collect();
    let used = primaries
        .iter()
        .map(|primary| detectors[*primary].clone())
        .collect();
    SpilloverMatrix::new(name, outputs, used, values)
}

/// Builds a spectral unmixing matrix from single-stain controls, with one
/// more row for each entry of `autofluorescence`.
///
/// The matrix covers all of `detectors`. Each row is a signature scaled so
/// that its brightest detector is 1. An unmixed value is then in the units
/// of that detector. FlowJo names every result after a detector, so each
/// row is named after its stain's detector, and each autofluorescence row
/// after the brightest detector that is still free.
pub fn build_spectral(
    name: &str,
    detectors: &[String],
    stains: &[StainControl],
    autofluorescence: &[Autofluorescence],
    options: BuildOptions,
) -> Result<SpilloverMatrix, CompError> {
    let m = detectors.len();
    let primaries = primaries(m, stains)?;
    let mut taken = vec![false; m];
    let mut outputs = Vec::new();
    let mut values = Vec::with_capacity((stains.len() + autofluorescence.len()) * m);
    for (stain, primary) in stains.iter().zip(&primaries) {
        let peak = (0..m).map(|j| signal(stain, j)).fold(f64::NEG_INFINITY, f64::max);
        values.extend((0..m).map(|j| clamp(signal(stain, j) / peak, options)));
        outputs.push(Output::labelled(detectors[*primary].clone(), stain.label.clone()));
        taken[*primary] = true;
    }
    for glow in autofluorescence {
        if glow.signal.len() != m || glow.signal.iter().any(|v| !v.is_finite()) {
            return Err(CompError::Invalid(format!(
                "autofluorescence {:?} does not have one median per detector",
                glow.label
            )));
        }
        let peak = glow.signal.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let free = (0..m)
            .filter(|j| !taken[*j])
            .max_by(|x, y| glow.signal[*x].total_cmp(&glow.signal[*y]))
            .ok_or_else(|| CompError::Invalid("there are more signals than detectors".into()))?;
        if peak <= 0.0 {
            return Err(CompError::Invalid(format!(
                "autofluorescence {:?} has no signal",
                glow.label
            )));
        }
        values.extend(glow.signal.iter().map(|v| clamp(v / peak, options)));
        outputs.push(Output::labelled(detectors[free].clone(), glow.label.clone()));
        taken[free] = true;
    }
    SpilloverMatrix::spectral(name, outputs, detectors.to_vec(), values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unmix::Unmixer;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn stain(label: &str, primary: Option<usize>, positive: &[f64], negative: &[f64]) -> StainControl {
        StainControl {
            label: label.into(),
            primary,
            positive: positive.to_vec(),
            negative: negative.to_vec(),
        }
    }

    #[test]
    fn medians_of_odd_and_even_counts() {
        assert_eq!(median(&mut []), None);
        assert_eq!(median(&mut [4.0]), Some(4.0));
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&mut [4.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(median(&mut [-1.0, -1.0, 5.0, 5.0]), Some(2.0));
    }

    #[test]
    fn compensation_from_controls_recovers_the_spillover() {
        // Truth: FITC spills 20% into PE, PE spills 5% into FITC and 10% into APC.
        let detectors = names(&["FITC-A", "PE-A", "APC-A", "FSC-A"]);
        let background = [100.0, 80.0, 50.0, 30000.0];
        let stains = [
            stain("FITC", None, &[10100.0, 2080.0, 50.0, 30000.0], &background),
            stain("PE", None, &[1100.0, 20080.0, 2050.0, 30000.0], &background),
            stain("APC", None, &[100.0, 80.0, 5050.0, 30000.0], &background),
        ];
        let matrix = build_compensation("built", &detectors, &stains, BuildOptions::default()).unwrap();
        assert_eq!(matrix.detectors(), ["FITC-A", "PE-A", "APC-A"]);
        assert_eq!(matrix.outputs()[1].label.as_deref(), Some("PE"));
        let want = [1.0, 0.2, 0.0, 0.05, 1.0, 0.1, 0.0, 0.0, 1.0];
        for (got, want) in matrix.values().iter().zip(want) {
            assert!((got - want).abs() < 1e-12, "{got} against {want}");
        }
        assert!(!matrix.spectral);
    }

    #[test]
    fn negative_spillover_is_clamped_unless_asked_for() {
        let detectors = names(&["A", "B"]);
        let stains = [
            stain("a", None, &[1000.0, 90.0], &[0.0, 100.0]),
            stain("b", None, &[0.0, 1000.0], &[0.0, 0.0]),
        ];
        let clamped = build_compensation("m", &detectors, &stains, BuildOptions::default()).unwrap();
        assert_eq!(clamped.value(0, 1), Some(0.0));
        let raw = build_compensation(
            "m",
            &detectors,
            &stains,
            BuildOptions {
                clamp_negative: false,
            },
        )
        .unwrap();
        assert_eq!(raw.value(0, 1), Some(-0.01));
    }

    #[test]
    fn stains_take_the_detector_they_name_or_the_brightest_free_one() {
        let detectors = names(&["D1", "D2", "D3"]);
        let zero = [0.0, 0.0, 0.0];
        // Both are brightest in D2. The second names D2, so the first gets D1.
        let stains = [
            stain("first", None, &[900.0, 1000.0, 10.0], &zero),
            stain("second", Some(1), &[100.0, 1000.0, 800.0], &zero),
        ];
        let matrix = build_spectral("m", &detectors, &stains, &[], BuildOptions::default()).unwrap();
        assert_eq!(matrix.outputs()[0].detector, "D1");
        assert_eq!(matrix.outputs()[1].detector, "D2");
        assert_eq!(matrix.output_names(), ["Comp-D1", "Comp-D2"]);
    }

    #[test]
    fn controls_that_cannot_be_used_are_refused() {
        let detectors = names(&["A", "B"]);
        let zero = [0.0, 0.0];
        let ok = stain("ok", None, &[10.0, 1.0], &zero);
        let cases = [
            vec![],
            vec![stain("short", None, &[1.0], &zero)],
            vec![stain("nan", None, &[f64::NAN, 1.0], &zero)],
            vec![stain("dim", None, &[0.0, -1.0], &zero)],
            vec![stain("far", Some(2), &[1.0, 1.0], &zero)],
            vec![
                stain("a", Some(0), &[1.0, 1.0], &zero),
                stain("b", Some(0), &[1.0, 1.0], &zero),
            ],
            vec![ok.clone(), ok.clone(), ok.clone()],
        ];
        for stains in cases {
            assert!(build_compensation("m", &detectors, &stains, BuildOptions::default()).is_err());
            assert!(build_spectral("m", &detectors, &stains, &[], BuildOptions::default()).is_err());
        }
        let glow = Autofluorescence {
            label: "AF".into(),
            signal: vec![0.0, 0.0],
        };
        assert!(build_spectral("m", &detectors, &[ok], &[glow], BuildOptions::default()).is_err());
    }

    /// Stained cells are the dye plus the cells' own glow. Controls made
    /// from cells give the dye's signature alone, and with an
    /// autofluorescence row the glow is fitted and removed per event.
    #[test]
    fn spectra_from_cells_remove_autofluorescence() {
        let detectors = names(&["V1", "V2", "B1", "B2", "B3", "R1"]);
        let dye_a = [0.05, 0.1, 1.0, 0.6, 0.2, 0.0];
        let dye_b = [0.0, 0.02, 0.1, 0.5, 1.0, 0.3];
        let glow = [1.0, 0.8, 0.5, 0.3, 0.1, 0.05];
        let cells = |a: f64, b: f64, af: f64| -> Vec<f64> {
            (0..6)
                .map(|j| a * dye_a[j] + b * dye_b[j] + af * glow[j])
                .collect()
        };
        let unstained = cells(0.0, 0.0, 400.0);
        let stains = [
            stain("A", None, &cells(20000.0, 0.0, 400.0), &unstained),
            stain("B", None, &cells(0.0, 8000.0, 400.0), &unstained),
        ];
        let af = [Autofluorescence {
            label: "Autofluorescence".into(),
            signal: unstained.clone(),
        }];
        let matrix = build_spectral("cells", &detectors, &stains, &af, BuildOptions::default()).unwrap();
        assert!(matrix.spectral);
        assert_eq!(matrix.output_names(), ["Comp-B1", "Comp-B3", "Comp-V1"]);
        for (row, truth) in [dye_a, dye_b, glow].iter().enumerate() {
            for (got, want) in matrix.row(row).unwrap().iter().zip(truth) {
                assert!((got - want).abs() < 1e-12, "row {row}: {got} against {want}");
            }
        }

        // A bright and a dim cell with different amounts of glow.
        let events = [cells(5000.0, 120.0, 250.0), cells(0.0, 0.0, 900.0)];
        let names: Vec<&str> = detectors.iter().map(String::as_str).collect();
        let unmixer = Unmixer::new(&matrix, &names).unwrap();
        let raw: Vec<Vec<f64>> = (0..6).map(|j| events.iter().map(|e| e[j]).collect()).collect();
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        let out = unmixer.apply(&columns).unwrap();
        let want = [[5000.0, 0.0], [120.0, 0.0], [250.0, 900.0]];
        for (got, want) in out.iter().zip(want) {
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 1e-8, "{g} against {w}");
            }
        }

        // Without the autofluorescence row the glow leaks into the dyes.
        let plain = build_spectral("cells", &detectors, &stains, &[], BuildOptions::default()).unwrap();
        let leaky = Unmixer::new(&plain, &names).unwrap().apply(&columns).unwrap();
        assert!(
            leaky[0][1] > 100.0,
            "an unstained cell reads {} of dye A",
            leaky[0][1]
        );
    }

    #[test]
    fn two_groups_are_told_apart() {
        // 900 dim events around 200 and 100 bright ones around 50,000.
        let mut values: Vec<f64> = (0..900)
            .map(|i| 200.0 + ((i * 37) % 300) as f64 - 150.0)
            .collect();
        values.extend((0..100).map(|i| 50000.0 * (1.0 + ((i * 13) % 50) as f64 / 100.0)));
        let threshold = threshold_between_groups(&values).unwrap();
        assert!(threshold > 349.0 && threshold < 50000.0, "threshold {threshold}");
        // Mostly bright, with dim events around zero and below.
        let mut values: Vec<f64> = (0..200).map(|i| ((i * 7) % 100) as f64 - 50.0).collect();
        values.extend((0..800).map(|i| 8000.0 + (i % 400) as f64 * 10.0));
        let threshold = threshold_between_groups(&values).unwrap();
        assert!(threshold > 50.0 && threshold < 8000.0, "threshold {threshold}");
        assert_eq!(threshold_between_groups(&[5.0; 20]), None);
        assert_eq!(threshold_between_groups(&[1.0]), None);
        assert_eq!(threshold_between_groups(&[f64::NAN, f64::INFINITY]), None);
    }
}
