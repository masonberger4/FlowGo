//! Plot data: the engine bins, the interface paints.
//!
//! Events never cross to the interface. A plot is sent as a [`Frame`]: a
//! small JSON header that describes the axes, followed by a grid of counts.
//! A 256 by 256 grid is 256 KiB whatever the size of the file, so the
//! interface's memory does not grow with the data.
//!
//! The header carries the tick marks, already placed and labelled, so the
//! interface needs no knowledge of the axis scale. A scale added here (such
//! as a biexponential one) draws correctly without a change to the plot
//! surface.
//!
//! What is here is a first, linear density plot, enough to show a sample as
//! soon as it is added. Its axes cover all but the most extreme events, and
//! those are drawn on the edges. Transforms, the other plot types and gates
//! build on the same frame.

use flowgo_cache::{Column, Values};
use serde::Serialize;

use crate::error::AppError;

/// The smallest and largest grid a frame can have, per side.
pub const BINS_RANGE: std::ops::RangeInclusive<u32> = 16..=1024;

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
    /// The parameter's short name, from `$PnN`.
    pub name: String,
    /// The parameter's longer label, from `$PnS`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The scale's name. Only `linear` exists so far.
    pub scale: &'static str,
    /// The value at the start of the axis.
    pub min: f64,
    /// The value at the end of the axis.
    pub max: f64,
    /// The tick marks, in order.
    pub ticks: Vec<Tick>,
}

impl Axis {
    /// A linear axis from `low` to `high`, with ticks at round values.
    pub fn linear(name: &str, label: Option<&str>, low: f64, high: f64) -> Axis {
        let (min, max) = if low.is_finite() && high.is_finite() && low < high {
            (low, high)
        } else if low.is_finite() && high.is_finite() {
            // No spread: one value, or no events at all.
            (low.min(0.0), if low > 0.0 { low } else { low.min(0.0) + 1.0 })
        } else {
            (0.0, 1.0)
        };
        let span = max - min;
        let step = nice_step(span / 5.0);
        let minor = step / 5.0;
        let top = min.abs().max(max.abs());

        // Ticks sit at whole multiples of the minor step, and every fifth is
        // labelled. The small allowance keeps a tick that is at an end of
        // the axis but for rounding.
        let first = (min / minor - 1e-9).ceil() as i64;
        let last = (max / minor + 1e-9).floor() as i64;
        let ticks = (first..=last)
            .map(|k| {
                let value = k as f64 * minor;
                Tick {
                    at: ((value - min) / span).clamp(0.0, 1.0),
                    label: (k % 5 == 0).then(|| tick_label(value, step, top)),
                }
            })
            .collect();
        Axis {
            name: name.to_owned(),
            label: label.map(str::to_owned),
            scale: "linear",
            min,
            max,
            ticks,
        }
    }
}

/// The nearest step of 1, 2 or 5 times a power of ten at or above `rough`.
fn nice_step(rough: f64) -> f64 {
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

/// What the engine needs to know about one axis of a density plot.
pub struct AxisSource<'a> {
    /// The column of values.
    pub column: &'a Column,
    /// The parameter's short name.
    pub name: &'a str,
    /// The parameter's longer label.
    pub label: Option<&'a str>,
}

/// Counts the events of two columns into a `bins` by `bins` grid on linear
/// axes.
///
/// Each axis starts at zero, or lower when the data goes below it, and ends
/// just past the 99.9th percentile, so that a few extreme events do not
/// squeeze the rest into a corner. Events beyond an axis are counted in the
/// bins along that edge, and the header says how many there are.
///
/// The data of the frame is `bins * bins` unsigned 32-bit counts, row by
/// row, the row of the lowest y first. Memory use is the grid plus one
/// window of each column, which the memory budget accounts for.
pub fn density(x: &AxisSource<'_>, y: &AxisSource<'_>, bins: u32) -> Result<Frame, AppError> {
    if !BINS_RANGE.contains(&bins) {
        return Err(AppError::invalid(format!(
            "A plot grid has {} to {} bins per side, not {bins}.",
            BINS_RANGE.start(),
            BINS_RANGE.end()
        )));
    }
    if x.column.len() != y.column.len() {
        return Err(AppError::internal("The two columns of a plot differ in length."));
    }
    let events = x.column.len();

    // First two passes, per column: its extent, then the part of it to show.
    let (x_low, x_high) = shown_range(x.column)?;
    let (y_low, y_high) = shown_range(y.column)?;
    let x_axis = Axis::linear(x.name, x.label, x_low, x_high);
    let y_axis = Axis::linear(y.name, y.label, y_low, y_high);

    // Last pass: the counts. One window of each column is held at a time.
    let side = bins as usize;
    let mut counts = vec![0u32; side * side];
    let x_scale = f64::from(bins) / (x_axis.max - x_axis.min);
    let y_scale = f64::from(bins) / (y_axis.max - y_axis.min);
    let last = side - 1;
    let mut shown = 0u64;
    let mut clipped = 0u64;
    for index in 0..x.column.window_count() {
        let x_window = x.column.window(index)?;
        let y_window = y.column.window(index)?;
        let mut add = |xv: f64, yv: f64| {
            if xv.is_finite() && yv.is_finite() {
                // A value beyond an axis lands in the bin at that edge: the
                // cast turns a negative position into 0, and `min` holds
                // the top.
                let col = (((xv - x_axis.min) * x_scale) as usize).min(last);
                let row = (((yv - y_axis.min) * y_scale) as usize).min(last);
                let inside =
                    (x_axis.min..=x_axis.max).contains(&xv) && (y_axis.min..=y_axis.max).contains(&yv);
                clipped += u64::from(!inside);
                let cell = &mut counts[row * side + col];
                *cell = cell.saturating_add(1);
                shown += 1;
            }
        };
        match (x_window.values(), y_window.values()) {
            (Values::F32(xs), Values::F32(ys)) => {
                xs.iter()
                    .zip(ys)
                    .for_each(|(a, b)| add(f64::from(*a), f64::from(*b)));
            }
            (Values::F64(xs), Values::F64(ys)) => xs.iter().zip(ys).for_each(|(a, b)| add(*a, *b)),
            (xs, ys) => xs.iter().zip(ys.iter()).for_each(|(a, b)| add(a, b)),
        }
    }

    let peak = counts.iter().copied().max().unwrap_or(0);
    let mut data = Vec::with_capacity(counts.len() * 4);
    for count in &counts {
        data.extend_from_slice(&count.to_le_bytes());
    }
    Ok(Frame {
        header: serde_json::json!({
            "kind": "density",
            "bins": [bins, bins],
            "events": events,
            "shown": shown,
            "clipped": clipped,
            "peak": peak,
            "x": x_axis,
            "y": y_axis,
        }),
        data,
    })
}

/// The share of a column's events that may lie beyond each end of its axis.
const TAIL: f64 = 0.001;

/// The number of steps the extent is cut into to find the percentiles.
const RANGE_STEPS: usize = 4096;

/// The range a linear axis shows for a column: from zero, or from the lowest
/// 0.1% of values when they are negative, to the highest 0.1%, with a little
/// room beyond, and never past the column's own extent.
fn shown_range(column: &Column) -> Result<(f64, f64), AppError> {
    let (low, high) = extent(column)?;
    if low >= high {
        return Ok((low.min(0.0), high));
    }
    let scale = RANGE_STEPS as f64 / (high - low);
    let mut steps = vec![0u64; RANGE_STEPS];
    let mut total = 0u64;
    let mut add = |value: f64| {
        if value.is_finite() {
            steps[(((value - low) * scale) as usize).min(RANGE_STEPS - 1)] += 1;
            total += 1;
        }
    };
    for window in column.windows() {
        match window?.values() {
            Values::F32(values) => values.iter().for_each(|v| add(f64::from(*v))),
            Values::F64(values) => values.iter().for_each(|v| add(*v)),
        }
    }

    // The step each tail ends in, counted from its own end.
    let allowed = (total as f64 * TAIL) as u64;
    let tail_end = |order: &mut dyn Iterator<Item = usize>| {
        let mut seen = 0u64;
        for step in order {
            seen += steps[step];
            if seen > allowed {
                return step;
            }
        }
        0
    };
    let low_step = tail_end(&mut (0..RANGE_STEPS));
    let high_step = tail_end(&mut (0..RANGE_STEPS).rev());
    let width = (high - low) / RANGE_STEPS as f64;
    let from = low + low_step as f64 * width;
    let to = low + (high_step + 1) as f64 * width;

    let room = (to - from.min(0.0)) * 0.02;
    let start = if from >= 0.0 { 0.0 } else { (from - room).max(low) };
    Ok((start, (to + room).min(high)))
}

/// The smallest and largest finite value of a column, or `(0, 0)` when it
/// has none.
fn extent(column: &Column) -> Result<(f64, f64), AppError> {
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for window in column.windows() {
        let window = window?;
        match window.values() {
            Values::F32(values) => {
                for v in values.iter().filter(|v| v.is_finite()) {
                    low = low.min(f64::from(*v));
                    high = high.max(f64::from(*v));
                }
            }
            Values::F64(values) => {
                for v in values.iter().filter(|v| v.is_finite()) {
                    low = low.min(*v);
                    high = high.max(*v);
                }
            }
        }
    }
    Ok(if low <= high { (low, high) } else { (0.0, 0.0) })
}

#[cfg(test)]
mod tests {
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
    }

    #[test]
    fn a_linear_axis_has_ticks_at_round_values() {
        let axis = Axis::linear("FSC-A", None, 0.0, 262_143.0);
        assert_eq!((axis.min, axis.max), (0.0, 262_143.0));
        let first = axis.ticks.first().unwrap();
        assert_eq!((first.at, first.label.as_deref()), (0.0, Some("0")));
        let labels: Vec<&str> = axis.ticks.iter().filter_map(|t| t.label.as_deref()).collect();
        assert_eq!(labels, ["0", "100K", "200K"]);
        // Minor ticks every 20K, the last at 260K.
        assert_eq!(axis.ticks.len(), 14);
        let last = axis.ticks.last().unwrap();
        assert!((last.at - 260_000.0 / 262_143.0).abs() < 1e-12);
        assert!(axis.ticks.windows(2).all(|w| w[0].at < w[1].at));

        // An axis that starts below zero keeps its ticks on round values.
        let axis = Axis::linear("B5-A", None, -3_500.0, 96_000.0);
        let labels: Vec<&str> = axis.ticks.iter().filter_map(|t| t.label.as_deref()).collect();
        assert_eq!(labels, ["0", "20K", "40K", "60K", "80K"]);
        assert!(axis.ticks.iter().all(|t| (0.0..=1.0).contains(&t.at)));
    }

    #[test]
    fn an_axis_copes_with_no_spread() {
        for (low, high) in [(0.0, 0.0), (5.0, 5.0), (-3.0, -3.0), (f64::NAN, 1.0), (2.0, 1.0)] {
            let axis = Axis::linear("x", None, low, high);
            assert!(axis.min < axis.max, "{low} to {high} gave {axis:?}");
            assert!(axis.ticks.len() >= 2);
            assert!(axis.ticks.iter().all(|t| (0.0..=1.0).contains(&t.at)));
        }
    }

    #[test]
    fn a_frame_starts_its_data_on_a_multiple_of_eight() {
        for header in [
            serde_json::json!({}),
            serde_json::json!({"kind": "density", "n": 12345}),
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
