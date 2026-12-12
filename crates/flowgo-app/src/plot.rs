//! Plot data: the engine bins, the interface paints.
//!
//! Events never cross to the interface. A plot is sent as a [`Frame`]: a
//! small JSON header that describes the axes, followed by counts. A two
//! parameter plot is a grid of counts and a histogram is a row of them, so
//! the interface's memory does not grow with the data, and it can draw a
//! dot plot, a density plot or contours from the same grid without asking
//! again.
//!
//! The header carries each axis ready to draw: its tick marks, placed and
//! labelled, and its curve, the data value at evenly spaced positions along
//! the axis. The interface places gates with the curve, so it needs no
//! knowledge of any scale's arithmetic, and a scale added to the engine
//! draws correctly without a change to the plot surface.
//!
//! Bins are even steps of the axis as it is drawn, whatever its scale.
//! Events beyond an end of an axis are counted in the bins along that edge,
//! where FlowJo piles them up as well.

use std::ops::Range;

use flowgo_gate::{CHUNK_EVENTS, EventMask, EventSource, ParameterId, Scale};
use serde::Serialize;

use crate::error::AppError;
use crate::gating::ScaleSpec;

/// The smallest and largest number of bins along one axis of a frame.
pub const BINS_RANGE: std::ops::RangeInclusive<u32> = 16..=1024;

/// The number of steps an axis's curve is sent in.
pub const CURVE_STEPS: usize = 1024;

/// A reply that carries numbers in bulk: a JSON header and raw data.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// What the data is and how to draw it.
    pub header: serde_json::Value,
    /// The numbers, little-endian.
    pub data: Vec<u8>,
}

impl Frame {
    /// The frame as one block of bytes:
    ///
    /// | Bytes | Content |
    /// |---|---|
    /// | 4 | `FGF1` |
    /// | 4 | Length of the header in bytes, little-endian |
    /// | n | The header, as UTF-8 JSON |
    /// | 0 to 7 | Zeros, so that the data starts at a multiple of 8 |
    /// | rest | The data |
    pub fn to_bytes(&self) -> Vec<u8> {
        let header = self.header.to_string().into_bytes();
        let mut out = Vec::with_capacity(16 + header.len() + self.data.len());
        out.extend_from_slice(b"FGF1");
        out.extend_from_slice(&u32::try_from(header.len()).unwrap_or(u32::MAX).to_le_bytes());
        out.extend_from_slice(&header);
        while out.len() % 8 != 0 {
            out.push(0);
        }
        out.extend_from_slice(&self.data);
        out
    }
}

/// One tick mark of an axis.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tick {
    /// Where the tick is along the axis, from 0 at its start to 1 at its end.
    pub at: f64,
    /// The text beside the tick. Minor ticks have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// One axis of a plot, ready to draw.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Axis {
    /// The parameter's position in the sample.
    pub index: usize,
    /// The parameter's short name, from `$PnN`.
    pub name: String,
    /// The parameter's longer label, from `$PnS`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The scale and its settings.
    pub scale: ScaleSpec,
    /// True when the scale is stored in the workspace for this sample, and
    /// false when it is FlowGo's default for the parameter.
    pub stored: bool,
    /// The data value at the start of the axis.
    pub min: f64,
    /// The data value at the end of the axis.
    pub max: f64,
    /// The tick marks, in order.
    pub ticks: Vec<Tick>,
    /// The data value at evenly spaced positions from the start of the axis
    /// to its end. A linear axis sends the two ends only.
    pub curve: Vec<f64>,
}

impl Axis {
    /// The axis of the parameter at `index` shown on `scale`.
    pub fn of(
        index: usize,
        name: &str,
        label: Option<&str>,
        scale: &Scale,
        stored: bool,
    ) -> Result<Axis, AppError> {
        let (min, max) = (scale.value_at(0.0), scale.value_at(1.0));
        let (ticks, curve) = match scale {
            Scale::Linear { .. } => (linear_ticks(min, max), vec![min, max]),
            _ => (
                decade_ticks(scale),
                (0..=CURVE_STEPS)
                    .map(|step| scale.value_at(step as f64 / CURVE_STEPS as f64))
                    .collect(),
            ),
        };
        Ok(Axis {
            index,
            name: name.to_owned(),
            label: label.map(str::to_owned),
            scale: ScaleSpec::of(scale)?,
            stored,
            min,
            max,
            ticks,
            curve,
        })
    }
}

/// Ticks at round values of a linear axis from `min` to `max`: a minor tick
/// at every fifth of a step and a label at every step.
pub fn linear_ticks(min: f64, max: f64) -> Vec<Tick> {
    let span = max - min;
    if !(span.is_finite() && span > 0.0) {
        return Vec::new();
    }
    let step = nice_step(span / 5.0);
    let minor = step / 5.0;
    let top = min.abs().max(max.abs());

    // Ticks sit at whole multiples of the minor step. The small allowance
    // keeps a tick that is at an end of the axis but for rounding.
    let first = (min / minor - 1e-9).ceil() as i64;
    let last = (max / minor + 1e-9).floor() as i64;
    (first..=last)
        .map(|k| {
            let value = k as f64 * minor;
            Tick {
                at: ((value - min) / span).clamp(0.0, 1.0),
                label: (k % 5 == 0).then(|| tick_label(value, step, top)),
            }
        })
        .collect()
}

/// The closest two labels of a decade axis may be, as a share of the axis.
const LABEL_GAP: f64 = 0.085;

/// The closest two ticks of a decade axis may be, as a share of the axis.
const TICK_GAP: f64 = 0.006;

/// Ticks of an axis that is logarithmic for large values: one at every
/// power of ten and at its multiples of two to nine, on both sides of zero
/// when the axis goes below it.
///
/// Near zero such an axis is close to linear and the decades crowd
/// together, so a label is left out when it would touch one already placed
/// (zero and the highest decades go first), and a tick is left out when it
/// would touch the one before it.
pub fn decade_ticks(scale: &Scale) -> Vec<Tick> {
    let (low, high) = (scale.value_at(0.0), scale.value_at(1.0));
    let top = low.abs().max(high.abs());
    if !(top.is_finite() && top > 0.0 && low < high) {
        return Vec::new();
    }
    let last_decade = top.log10().ceil() as i32;
    let first_decade = if low > 0.0 { low.log10().floor() as i32 } else { 0 };
    let on_axis = |value: f64| (low..=high).contains(&value);

    // Labels, in order of importance: zero, then the decades from the top.
    let mut wanted = vec![0.0];
    wanted.extend((first_decade..=last_decade).rev().map(|k| 10f64.powi(k)));
    wanted.extend((first_decade..=last_decade).rev().map(|k| -(10f64.powi(k))));
    let mut labels: Vec<(f64, String)> = Vec::new();
    for value in wanted.into_iter().filter(|v| on_axis(*v)) {
        let at = scale.position(value);
        if labels.iter().all(|(other, _)| (other - at).abs() >= LABEL_GAP) {
            labels.push((at, decade_label(value)));
        }
    }

    let mut marks: Vec<f64> = Vec::new();
    for decade in first_decade..=last_decade {
        for multiple in 1..=9 {
            let value = f64::from(multiple) * 10f64.powi(decade);
            marks.extend(
                [value, -value]
                    .into_iter()
                    .filter(|v| on_axis(*v))
                    .map(|v| scale.position(v)),
            );
        }
    }
    marks.sort_by(f64::total_cmp);

    let mut ticks: Vec<Tick> = labels
        .into_iter()
        .map(|(at, label)| Tick {
            at: at.clamp(0.0, 1.0),
            label: Some(label),
        })
        .collect();
    let labelled: Vec<f64> = ticks.iter().map(|tick| tick.at).collect();
    let mut before = f64::NEG_INFINITY;
    for at in marks {
        let free = labelled.iter().all(|other| (other - at).abs() >= TICK_GAP);
        if free && at - before >= TICK_GAP {
            ticks.push(Tick { at, label: None });
            before = at;
        }
    }
    ticks.sort_by(|a, b| a.at.total_cmp(&b.at));
    ticks
}

/// The label of a power of ten: `0`, `100`, `10K`, `1M`, `-1K`.
fn decade_label(value: f64) -> String {
    let size = value.abs();
    let text = if size == 0.0 {
        return "0".to_owned();
    } else if size >= 1e9 {
        format!("{}G", size / 1e9)
    } else if size >= 1e6 {
        format!("{}M", size / 1e6)
    } else if size >= 1e3 {
        format!("{}K", size / 1e3)
    } else {
        format!("{size}")
    };
    if value < 0.0 { format!("-{text}") } else { text }
}

/// The nearest step of 1, 2 or 5 times a power of ten at or above `rough`.
pub(crate) fn nice_step(rough: f64) -> f64 {
    if !rough.is_finite() || rough <= 0.0 {
        return 1.0;
    }
    let power = 10f64.powf(rough.log10().floor());
    let ratio = rough / power;
    let factor = if ratio <= 1.0 {
        1.0
    } else if ratio <= 2.0 {
        2.0
    } else if ratio <= 5.0 {
        5.0
    } else {
        10.0
    };
    factor * power
}

/// A short label for a tick value: `0`, `50K`, `1.5M`, `0.25`. `step` is the
/// distance between labelled ticks and `top` the largest magnitude on the
/// axis, which picks one unit for all of its labels.
fn tick_label(value: f64, step: f64, top: f64) -> String {
    // A value that is zero but for rounding is zero.
    if value.abs() < step * 1e-9 {
        return "0".to_owned();
    }
    let (unit, suffix) = if top >= 1e9 {
        (1e9, "G")
    } else if top >= 1e6 {
        (1e6, "M")
    } else if top >= 1e4 {
        (1e3, "K")
    } else {
        (1.0, "")
    };
    let (scaled, scaled_step) = (value / unit, step / unit);
    // Enough decimals to tell neighbouring ticks apart, and no more.
    let decimals = if scaled_step >= 1.0 {
        0
    } else {
        (-scaled_step.log10().floor()).clamp(0.0, 6.0) as usize
    };
    format!("{scaled:.decimals$}{suffix}")
}

/// Finds the bin of a value along one axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Placer {
    bins: usize,
    kind: PlacerKind,
}

#[derive(Debug, Clone, PartialEq)]
enum PlacerKind {
    /// Bins of equal width in data units.
    Linear { min: f64, per_value: f64 },
    /// Bins of any width.
    Edges {
        /// The data values where one bin ends and the next begins.
        edges: Vec<f64>,
        /// A first guess for every value, by the top 16 bits of the value
        /// in single precision: the bin of the smallest value that has
        /// those bits. See [`starts`].
        start: Vec<u16>,
    },
}

/// The first guesses of a [`Placer`] for `edges`.
///
/// The top 16 bits of a single-precision number are its sign, its exponent
/// and seven bits of its fraction, so the numbers that share them lie
/// within 0.8% of one another: closer than the edges of the finest plot on
/// a logarithmic axis, and near zero far closer than the edges of any. The
/// bin of the smallest of them is therefore the value's own bin or the one
/// before it, and finding the bin of an event takes one lookup and a
/// comparison or two, where a search of the edges takes ten.
fn starts(edges: &[f64]) -> Vec<u16> {
    let mut start = vec![0u16; 1 << 16];
    let mut fill = |keys: &mut dyn Iterator<Item = u32>, low_bits: u32| {
        // The keys come in order of value, so the bin only moves up.
        let mut bin = 0;
        for key in keys {
            let smallest = f64::from(f32::from_bits((key << 16) | low_bits));
            while bin < edges.len() && edges[bin] <= smallest {
                bin += 1;
            }
            start[key as usize] = bin as u16;
        }
    };
    // Zero and above, up to infinity: a larger key is a larger value, and
    // the smallest value of a key has zeros below it.
    fill(&mut (0..=0x7F80), 0);
    // Below zero, from the most negative: a larger key is a more negative
    // value, and the smallest value of a key has ones below it. Minus
    // infinity keeps bin 0.
    fill(&mut (0x8000..=0xFF7F).rev(), 0xFFFF);
    start
}

impl Placer {
    /// A placer that cuts the axis of `scale` into `bins` even steps.
    pub fn new(scale: &Scale, bins: u32) -> Result<Placer, AppError> {
        if !BINS_RANGE.contains(&bins) {
            return Err(AppError::invalid(format!(
                "A plot has {} to {} bins along an axis, not {bins}.",
                BINS_RANGE.start(),
                BINS_RANGE.end()
            )));
        }
        let kind = match scale {
            Scale::Linear { min, max } => PlacerKind::Linear {
                min: *min,
                per_value: f64::from(bins) / (max - min),
            },
            // Solving a scale's equation once per edge is far cheaper
            // than solving it once per event.
            other => {
                let edges: Vec<f64> = (1..bins)
                    .map(|edge| other.value_at(f64::from(edge) / f64::from(bins)))
                    .collect();
                PlacerKind::Edges {
                    start: starts(&edges),
                    edges,
                }
            }
        };
        Ok(Placer {
            bins: bins as usize,
            kind,
        })
    }

    /// The number of bins.
    pub fn bins(&self) -> usize {
        self.bins
    }

    /// The bin of `value`, which must not be NaN. A value beyond an end of
    /// the axis is in the bin at that end.
    #[inline]
    pub fn bin(&self, value: f64) -> usize {
        match &self.kind {
            // The cast turns a position below the axis into 0.
            PlacerKind::Linear { min, per_value } => {
                (((value - min) * per_value) as usize).min(self.bins - 1)
            }
            PlacerKind::Edges { edges, start } => {
                let mut bin = usize::from(start[((value as f32).to_bits() >> 16) as usize]);
                while bin < edges.len() && edges[bin] <= value {
                    bin += 1;
                }
                // Rounding to single precision can carry a value over an
                // edge that it is below.
                while bin > 0 && value < edges[bin - 1] {
                    bin -= 1;
                }
                bin
            }
        }
    }
}

/// The counts of a plot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counts {
    /// The count of every bin. For a grid, row by row, the row of the
    /// lowest y first.
    pub counts: Vec<u32>,
    /// The events counted: the population's events that have a value on
    /// every axis.
    pub shown: u64,
}

impl Counts {
    /// The largest count of a bin.
    pub fn peak(&self) -> u32 {
        self.counts.iter().copied().max().unwrap_or(0)
    }

    /// The counts as the data of a frame: unsigned 32-bit, little-endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut data = Vec::with_capacity(self.counts.len() * 4);
        for count in &self.counts {
            data.extend_from_slice(&count.to_le_bytes());
        }
        data
    }
}

pub(crate) fn read_error(error: &flowgo_gate::SourceError) -> AppError {
    AppError::new("cache", format!("The events could not be read: {error}"))
}

/// Calls `each` with the place in the block of every event of the block
/// that is in the population. The block starts at the event `first`, which
/// is a multiple of 64.
#[inline]
pub(crate) fn selected(mask: Option<&EventMask>, first: usize, len: usize, mut each: impl FnMut(usize)) {
    match mask {
        None => (0..len).for_each(each),
        Some(mask) => {
            let words = &mask.words()[first / 64..(first + len).div_ceil(64)];
            for (index, word) in words.iter().enumerate() {
                let mut bits = *word;
                while bits != 0 {
                    let place = index * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    if place < len {
                        each(place);
                    }
                }
            }
        }
    }
}

pub(crate) fn check_mask(mask: Option<&EventMask>, events: u64) -> Result<(), AppError> {
    match mask {
        Some(mask) if mask.len() as u64 != events => Err(AppError::internal(
            "A population's events do not match its sample.",
        )),
        _ => Ok(()),
    }
}

/// The blocks the events `range` are read in. Every block starts at a
/// multiple of [`CHUNK_EVENTS`].
pub(crate) fn blocks(range: Range<u64>) -> impl Iterator<Item = (u64, usize)> {
    let chunk = CHUNK_EVENTS as u64;
    (range.start / chunk..range.end.div_ceil(chunk)).map(move |block| {
        let first = block * chunk;
        (first, (range.end - first).min(chunk) as usize)
    })
}

/// Counts the events of a population into a grid on two parameters.
///
/// `mask` is the population, or `None` for every event. Memory use is the
/// grid and one block of each parameter.
pub fn grid<S: EventSource + ?Sized>(
    source: &mut S,
    x: (ParameterId, &Placer),
    y: (ParameterId, &Placer),
    mask: Option<&EventMask>,
) -> Result<Counts, AppError> {
    let events = source.event_count();
    check_mask(mask, events)?;
    let (columns, rows) = (x.1.bins(), y.1.bins());
    let mut counts = vec![0u32; columns * rows];
    let mut shown = 0u64;
    let mut xs = vec![0.0; CHUNK_EVENTS];
    let mut ys = vec![0.0; CHUNK_EVENTS];
    for (first, len) in blocks(0..events) {
        let (xs, ys) = (&mut xs[..len], &mut ys[..len]);
        source.read(x.0, first, xs).map_err(|e| read_error(&e))?;
        source.read(y.0, first, ys).map_err(|e| read_error(&e))?;
        selected(mask, first as usize, len, |place| {
            let (xv, yv) = (xs[place], ys[place]);
            if !(xv.is_nan() || yv.is_nan()) {
                let cell = &mut counts[y.1.bin(yv) * columns + x.1.bin(xv)];
                *cell = cell.saturating_add(1);
                shown += 1;
            }
        });
    }
    Ok(Counts { counts, shown })
}

/// Counts the events of a population into the bins of one parameter.
pub fn histogram<S: EventSource + ?Sized>(
    source: &mut S,
    x: (ParameterId, &Placer),
    mask: Option<&EventMask>,
) -> Result<Counts, AppError> {
    let events = source.event_count();
    check_mask(mask, events)?;
    let mut counts = vec![0u32; x.1.bins()];
    let mut shown = 0u64;
    let mut xs = vec![0.0; CHUNK_EVENTS];
    for (first, len) in blocks(0..events) {
        let xs = &mut xs[..len];
        source.read(x.0, first, xs).map_err(|e| read_error(&e))?;
        selected(mask, first as usize, len, |place| {
            let xv = xs[place];
            if !xv.is_nan() {
                let cell = &mut counts[x.1.bin(xv)];
                *cell = cell.saturating_add(1);
                shown += 1;
            }
        });
    }
    Ok(Counts { counts, shown })
}

/// Up to about `at_most` values of one parameter among the events of a
/// population, taken at even steps through them, for working out a range
/// that suits them. Values that are not numbers are left out.
pub fn values<S: EventSource + ?Sized>(
    source: &mut S,
    parameter: ParameterId,
    mask: Option<&EventMask>,
    at_most: usize,
) -> Result<Vec<f64>, AppError> {
    let events = source.event_count();
    check_mask(mask, events)?;
    let of = mask.map_or(events, EventMask::count);
    let step = of.div_ceil(at_most.max(1) as u64).max(1);
    let mut values = Vec::with_capacity(of.div_ceil(step) as usize);
    let mut met = 0u64;
    let mut xs = vec![0.0; CHUNK_EVENTS];
    for (first, len) in blocks(0..events) {
        let xs = &mut xs[..len];
        source.read(parameter, first, xs).map_err(|e| read_error(&e))?;
        selected(mask, first as usize, len, |place| {
            if met % step == 0 && xs[place].is_finite() {
                values.push(xs[place]);
            }
            met += 1;
        });
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use flowgo_gate::{BiexSettings, Columns, LogSettings};

    use super::*;

    #[test]
    fn steps_are_one_two_or_five() {
        assert_eq!(nice_step(0.7), 1.0);
        assert_eq!(nice_step(1.0), 1.0);
        assert_eq!(nice_step(1.2), 2.0);
        assert_eq!(nice_step(3.0), 5.0);
        assert_eq!(nice_step(52_428.8), 100_000.0);
        assert_eq!(nice_step(0.03), 0.05);
        assert_eq!(nice_step(0.0), 1.0);
        assert_eq!(nice_step(f64::NAN), 1.0);
    }

    #[test]
    fn labels_are_short() {
        assert_eq!(tick_label(0.0, 50_000.0, 250_000.0), "0");
        assert_eq!(tick_label(150_000.0, 50_000.0, 250_000.0), "150K");
        assert_eq!(tick_label(1_500_000.0, 500_000.0, 2_000_000.0), "1.5M");
        assert_eq!(tick_label(1_000_000.0, 500_000.0, 2_000_000.0), "1.0M");
        assert_eq!(tick_label(2_000_000_000.0, 1e9, 4e9), "2G");
        assert_eq!(tick_label(4_000.0, 1_000.0, 5_000.0), "4000");
        assert_eq!(tick_label(0.25, 0.05, 0.3), "0.25");
        assert_eq!(tick_label(-200.0, 100.0, 500.0), "-200");
        assert_eq!(tick_label(1e-14, 100.0, 500.0), "0");
        assert_eq!(decade_label(0.0), "0");
        assert_eq!(decade_label(100.0), "100");
        assert_eq!(decade_label(10_000.0), "10K");
        assert_eq!(decade_label(-1_000.0), "-1K");
        assert_eq!(decade_label(1e7), "10M");
    }

    fn labels(ticks: &[Tick]) -> Vec<&str> {
        ticks.iter().filter_map(|t| t.label.as_deref()).collect()
    }

    #[test]
    fn a_linear_axis_has_ticks_at_round_values() {
        let ticks = linear_ticks(0.0, 262_143.0);
        let first = ticks.first().unwrap();
        assert_eq!((first.at, first.label.as_deref()), (0.0, Some("0")));
        assert_eq!(labels(&ticks), ["0", "100K", "200K"]);
        // Minor ticks every 20K, the last at 260K.
        assert_eq!(ticks.len(), 14);
        let last = ticks.last().unwrap();
        assert!((last.at - 260_000.0 / 262_143.0).abs() < 1e-12);
        assert!(ticks.windows(2).all(|w| w[0].at < w[1].at));

        // An axis that starts below zero keeps its ticks on round values.
        let ticks = linear_ticks(-3_500.0, 96_000.0);
        assert_eq!(labels(&ticks), ["0", "20K", "40K", "60K", "80K"]);
        assert!(ticks.iter().all(|t| (0.0..=1.0).contains(&t.at)));
    }

    #[test]
    fn a_log_axis_labels_its_decades() {
        let scale = Scale::log(LogSettings {
            offset: 1.0,
            decades: 5.0,
        })
        .unwrap();
        let ticks = decade_ticks(&scale);
        assert_eq!(labels(&ticks), ["1", "10", "100", "1K", "10K", "100K"]);
        // Eight minor ticks between two decades.
        assert_eq!(ticks.len(), 6 + 5 * 8);
        assert!(ticks.windows(2).all(|w| w[0].at < w[1].at));
        let axis = Axis::of(3, "B1-H", Some("CD3"), &scale, true).unwrap();
        assert_eq!(axis.curve.len(), CURVE_STEPS + 1);
        assert!((axis.min - 1.0).abs() < 1e-9 && (axis.max - 100_000.0).abs() < 1e-6);
        assert!(axis.curve.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_biexponential_axis_keeps_its_labels_apart() {
        let scale = Scale::biex(BiexSettings {
            pos: 4.42,
            neg: 0.0,
            width_basis: -10.0,
            max_range: 262_144.0,
        })
        .unwrap();
        let ticks = decade_ticks(&scale);
        let named = labels(&ticks);
        assert!(named.contains(&"0"), "{named:?}");
        assert!(
            named.contains(&"100K") && named.contains(&"10K") && named.contains(&"1K"),
            "{named:?}"
        );
        let at: Vec<f64> = ticks.iter().filter(|t| t.label.is_some()).map(|t| t.at).collect();
        assert!(at.windows(2).all(|w| w[1] - w[0] >= LABEL_GAP), "{at:?}");
        assert!(ticks.windows(2).all(|w| w[0].at < w[1].at));
        assert!(ticks.iter().all(|t| (0.0..=1.0).contains(&t.at)));
    }

    #[test]
    fn a_placer_agrees_with_the_scale() {
        let scales = [
            Scale::linear(-100.0, 1_000.0).unwrap(),
            Scale::log(LogSettings {
                offset: 1.0,
                decades: 4.0,
            })
            .unwrap(),
            Scale::biex(BiexSettings {
                pos: 4.42,
                neg: 0.0,
                width_basis: -10.0,
                max_range: 262_144.0,
            })
            .unwrap(),
        ];
        for scale in &scales {
            for bins in [16, 100, 256, 1024] {
                let placer = Placer::new(scale, bins).unwrap();
                for step in 0..4_000 {
                    // Positions from a little below the axis to a little above it.
                    let position = -0.1 + 1.2 * f64::from(step) / 4_000.0;
                    let value = scale.value_at(position);
                    let expected = (scale.position(value) * f64::from(bins))
                        .floor()
                        .clamp(0.0, f64::from(bins - 1));
                    let got = placer.bin(value) as f64;
                    // A value on an edge may fall either side of it.
                    assert!(
                        (got - expected).abs() <= 1.0,
                        "{scale:?} {bins} {value}: {got} for {expected}"
                    );
                }
                // Exactly the bin a plain search of the edges finds, for
                // values of every size and sign.
                if let PlacerKind::Edges { edges, .. } = &placer.kind {
                    let mut probe = -1.0e9_f64;
                    while probe < 1.0e9 {
                        for value in [probe, f64::from(probe as f32), probe * 1.000_000_1] {
                            let searched = edges.partition_point(|edge| *edge <= value);
                            assert_eq!(placer.bin(value), searched, "{scale:?} {bins} {value}");
                        }
                        probe = if probe.abs() < 1e-3 {
                            1e-3
                        } else if probe < 0.0 {
                            probe / 1.37
                        } else {
                            probe * 1.37
                        };
                    }
                    for edge in edges {
                        for value in [*edge, edge - edge.abs() * 1e-12, edge + edge.abs() * 1e-12] {
                            let searched = edges.partition_point(|other| *other <= value);
                            assert_eq!(placer.bin(value), searched, "{scale:?} {bins} at the edge {edge}");
                        }
                    }
                }
                assert_eq!(placer.bin(f64::NEG_INFINITY), 0);
                assert_eq!(placer.bin(f64::INFINITY), bins as usize - 1);
            }
        }
        assert!(Placer::new(&scales[0], 8).is_err());
        assert!(Placer::new(&scales[0], 2_000).is_err());
    }

    #[test]
    fn a_grid_counts_the_population_and_nothing_else() {
        // 200,000 events, so that the grid crosses block boundaries.
        let events = 200_000usize;
        let xs: Vec<f64> = (0..events).map(|i| (i % 1_000) as f64).collect();
        let ys: Vec<f64> = (0..events)
            .map(|i| if i == 7 { f64::NAN } else { (i / 1_000) as f64 })
            .collect();
        let mut source = Columns::new(vec![xs.clone(), ys.clone()]).unwrap();
        let x = Placer::new(&Scale::linear(0.0, 1_000.0).unwrap(), 100).unwrap();
        let y = Placer::new(&Scale::linear(0.0, 200.0).unwrap(), 50).unwrap();

        let all = grid(&mut source, (0, &x), (1, &y), None).unwrap();
        assert_eq!(all.shown, events as u64 - 1);
        assert_eq!(all.counts.iter().map(|c| u64::from(*c)).sum::<u64>(), all.shown);
        // Ten x values and four y values share a bin.
        assert_eq!(all.counts[100 * 49 + 99], 40);
        assert_eq!(all.peak(), 40);

        let mut mask = EventMask::new(events);
        for index in (0..events).filter(|i| i % 3 == 0) {
            mask.insert(index);
        }
        let some = grid(&mut source, (0, &x), (1, &y), Some(&mask)).unwrap();
        let mut expected = vec![0u32; 100 * 50];
        for index in (0..events).filter(|i| i % 3 == 0 && *i != 7) {
            expected[y.bin(ys[index]) * 100 + x.bin(xs[index])] += 1;
        }
        assert_eq!(some.counts, expected);
        assert_eq!(some.shown, mask.count());

        let row = histogram(&mut source, (0, &x), Some(&mask)).unwrap();
        assert_eq!(row.counts.len(), 100);
        assert_eq!(row.shown, mask.count());
        assert_eq!(
            histogram(&mut source, (1, &y), None).unwrap().shown,
            events as u64 - 1
        );

        let short = EventMask::new(10);
        assert!(grid(&mut source, (0, &x), (1, &y), Some(&short)).is_err());
    }

    #[test]
    fn a_frame_starts_its_data_on_a_multiple_of_eight() {
        for header in [
            serde_json::json!({}),
            serde_json::json!({"kind": "grid", "n": 12345}),
        ] {
            let frame = Frame {
                header: header.clone(),
                data: vec![1, 2, 3, 4],
            };
            let bytes = frame.to_bytes();
            assert_eq!(&bytes[..4], b"FGF1");
            let len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
            let parsed: serde_json::Value = serde_json::from_slice(&bytes[8..8 + len]).unwrap();
            assert_eq!(parsed, header);
            let start = (8 + len).next_multiple_of(8);
            assert_eq!(&bytes[start..], &[1, 2, 3, 4]);
        }
    }
}
