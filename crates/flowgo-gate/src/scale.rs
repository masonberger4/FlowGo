//! Axis scales, and how a value on a scale becomes an integer gate bin.
//!
//! FlowJo does not test events against a gate's exact outline. It first
//! snaps every event and every gate vertex to an integer grid, 256 steps per
//! axis by default, and the snapping depends on the axis scale:
//!
//! * A linear axis **rounds**: `bin = floor((x - min) / (max - min) * N + 0.5)`.
//! * A biexponential axis **floors**: the value's integer channel in FlowJo's
//!   4096-channel table, divided by `4096 / N`.
//!
//! Both rules were recovered from the counts FlowJo 10.10.1 stored in real
//! workspaces, and they reproduce every one of those counts. See the crate
//! documentation for what has and has not been checked against FlowJo.

use std::sync::Arc;

use crate::error::GateError;

/// Channels in FlowJo's biexponential table. The table has one more value
/// than this, for channels 0 to 4096.
pub const BIEX_CHANNELS: usize = 4096;

/// The grid FlowJo gates on unless a gate says otherwise (`gateResolution`).
pub const FLOWJO_RESOLUTION: u32 = 256;

/// The largest gate resolution this crate accepts.
pub const MAX_RESOLUTION: u32 = 4096;

/// Bin of an event that has no place on the axis (a NaN value). Such an
/// event is in no gate.
pub(crate) const NO_BIN: u16 = u16::MAX;

/// Vertex bins are kept inside this bound so the polygon arithmetic cannot
/// overflow. It is far outside any grid, so it changes no result.
const VERTEX_BIN_LIMIT: f64 = 1.0e12;

/// The four numbers that define a FlowJo biexponential scale, as FlowJo
/// writes them on a `transforms:biex` element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiexSettings {
    /// `transforms:pos`, the positive decades.
    pub pos: f64,
    /// `transforms:neg`, the extra negative decades.
    pub neg: f64,
    /// `transforms:width`, the width basis. Always negative, such as -10 or
    /// -100.
    pub width_basis: f64,
    /// `transforms:maxRange`, the top of the scale in data units.
    pub max_range: f64,
}

/// FlowJo's biexponential table: the data value at each of the channels 0 to
/// 4096, strictly increasing.
///
/// The construction follows the open-source `flowjo_biexp` of flowWorkspace,
/// corrected against FlowJo's stored numbers in three places that the counts
/// are sensitive to: the root is solved to full precision, the exponent
/// divides by 4097 and not 4096, and the table has 4096 channels however
/// short the `length` attribute in the workspace is.
#[derive(Debug, Clone, PartialEq)]
pub struct BiexTable {
    settings: BiexSettings,
    zero: usize,
    values: Box<[f64]>,
}

impl BiexTable {
    /// Builds the table for one set of biexponential settings.
    pub fn new(settings: BiexSettings) -> Result<BiexTable, GateError> {
        let BiexSettings {
            pos,
            neg,
            width_basis,
            max_range,
        } = settings;
        if !(pos.is_finite() && neg.is_finite() && width_basis.is_finite() && max_range.is_finite()) {
            return Err(GateError::InvalidScale(
                "a biexponential setting is not a finite number".into(),
            ));
        }
        if width_basis >= 0.0 {
            return Err(GateError::InvalidScale(format!(
                "the biexponential width basis must be negative, not {width_basis}"
            )));
        }
        if max_range <= 0.0 {
            return Err(GateError::InvalidScale(format!(
                "the biexponential maximum must be above zero, not {max_range}"
            )));
        }

        let channels = BIEX_CHANNELS as f64;
        let mut width = (-width_basis).log10();
        if !(0.5..=3.0).contains(&width) {
            width = 0.5;
        }
        let mut decades = pos - width / 2.0;
        let extra = neg.max(0.0) + width / 2.0;
        if decades <= 0.0 {
            return Err(GateError::InvalidScale(format!(
                "{pos} positive decades are too few for this width"
            )));
        }
        // Truncation is part of the rule.
        let zero = ((extra * channels / (extra + decades)) as usize).min(BIEX_CHANNELS / 2);
        if zero > 0 {
            decades = extra * channels / zero as f64;
        }
        width /= 2.0 * decades;
        let positive_range = std::f64::consts::LN_10 * decades;
        let minimum = max_range / positive_range.exp();
        let negative_range = log_root(positive_range, width);

        let n = BIEX_CHANNELS + 1;
        let scale = ((positive_range + negative_range) * (width + extra / decades)).exp();
        let term = |j: usize| {
            let t = j as f64 / n as f64;
            (t * positive_range).exp() - scale * (t * -negative_range).exp()
        };
        let at_zero = term(zero);
        let mut values: Box<[f64]> = (0..n).map(|j| minimum * (term(j) - at_zero)).collect();
        // Below the zero channel the table is the mirror image of the part
        // above it.
        for j in 0..zero {
            values[j] = -values[2 * zero - j];
        }

        if values.iter().any(|v| !v.is_finite()) || values.windows(2).any(|w| w[0] >= w[1]) {
            return Err(GateError::InvalidScale(
                "these biexponential settings do not give an increasing scale".into(),
            ));
        }
        Ok(BiexTable {
            settings,
            zero,
            values,
        })
    }

    /// The settings the table was built from.
    pub fn settings(&self) -> BiexSettings {
        self.settings
    }

    /// The channel whose value is exactly 0.
    pub fn zero_channel(&self) -> usize {
        self.zero
    }

    /// The data value at every channel, 0 to 4096.
    pub fn values(&self) -> &[f64] {
        &self.values
    }

    /// The integer channel FlowJo gives a value, 0 to 4095: the last channel
    /// whose table value is not above it. Values below the table get channel
    /// 0, and so does NaN. Values at or above the top of the table get 4095,
    /// which is where a detector's saturated events end up.
    #[inline]
    pub fn channel(&self, value: f64) -> u16 {
        let at_or_below = self.values.partition_point(|edge| *edge <= value);
        at_or_below.saturating_sub(1).min(BIEX_CHANNELS - 1) as u16
    }

    /// The data value at a channel that need not be whole, by linear
    /// interpolation between the two channels around it.
    pub fn value_at(&self, channel: f64) -> f64 {
        if channel.is_nan() {
            return f64::NAN;
        }
        let last = self.values.len() - 2;
        let below = (channel.floor().max(0.0) as usize).min(last);
        let (lo, hi) = (self.values[below], self.values[below + 1]);
        lo + (channel - below as f64) * (hi - lo)
    }
}

/// Root `d` of `2 (ln d - ln b) + w (d + b) = 0` between 0 and `b`: Newton's
/// method with a bisection fallback, run until it stops moving.
///
/// Open-source ports that test convergence on integers stop early. That
/// shifts the table by about 8 data units between 1e4 and 1e5 and breaks
/// exact agreement with FlowJo, so this one runs to full precision.
fn log_root(b: f64, w: f64) -> f64 {
    if w == 0.0 {
        return b;
    }
    let (mut lo, mut hi) = (0.0_f64, b);
    let mut d = (lo + hi) / 2.0;
    let mut step_before = (lo - hi).abs();
    let fb = -2.0 * b.ln() + w * b;
    // The first evaluation uses `w * b`, as FlowJo's own code is reported to.
    let mut f = 2.0 * d.ln() + w * b + fb;
    let mut df = 2.0 / d + w;
    for _ in 0..100 {
        let step;
        if ((d - hi) * df - f) * ((d - lo) * df - f) >= 0.0 || (2.0 * f).abs() > (step_before * df).abs() {
            step = (hi - lo) / 2.0;
            d = lo + step;
            if d == lo {
                return d;
            }
        } else {
            step = f / df;
            let before = d;
            d -= step;
            if d == before {
                return d;
            }
        }
        if step.abs() < 1.0e-12 {
            return d;
        }
        step_before = step;
        f = 2.0 * d.ln() + w * d + fb;
        df = 2.0 / d + w;
        if f < 0.0 {
            lo = d;
        } else {
            hi = d;
        }
    }
    d
}

/// The scale a parameter is shown on. Gate counts depend on it, so every
/// sample keeps one per parameter, and changing it re-evaluates the gates.
///
/// Log and other scales are not here yet: no gate on one has been checked
/// against FlowJo.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Scale {
    /// A linear axis from `min` to `max` (`minRange` and `maxRange` of a
    /// `transforms:linear` element).
    Linear {
        /// The low end of the axis, in data units.
        min: f64,
        /// The high end of the axis, in data units.
        max: f64,
    },
    /// A FlowJo biexponential axis. Tables are shared, since every sample of
    /// a plate usually has the same settings.
    Biex(Arc<BiexTable>),
}

impl Scale {
    /// A linear axis. Fails unless `max` is above `min` and both are finite.
    pub fn linear(min: f64, max: f64) -> Result<Scale, GateError> {
        if min.is_finite() && max.is_finite() && max > min {
            Ok(Scale::Linear { min, max })
        } else {
            Err(GateError::InvalidScale(format!(
                "a linear axis cannot run from {min} to {max}"
            )))
        }
    }

    /// A biexponential axis with a table of its own.
    pub fn biex(settings: BiexSettings) -> Result<Scale, GateError> {
        Ok(Scale::Biex(Arc::new(BiexTable::new(settings)?)))
    }
}

/// One axis of one gate: a scale together with a resolution.
#[derive(Debug, Clone)]
pub(crate) enum Binner {
    Linear {
        min: f64,
        max: f64,
        n: f64,
        last: f64,
    },
    Biex {
        edges: Vec<f64>,
        last: usize,
        table: Arc<BiexTable>,
    },
}

impl Binner {
    pub(crate) fn new(scale: &Scale, resolution: u32) -> Result<Binner, GateError> {
        if resolution == 0 || resolution > MAX_RESOLUTION {
            return Err(GateError::UnsupportedResolution(resolution));
        }
        match scale {
            Scale::Linear { min, max } => {
                // The fields are public, so check again what `Scale::linear` checks.
                if !(min.is_finite() && max.is_finite() && max > min) {
                    return Err(GateError::InvalidScale(format!(
                        "a linear axis cannot run from {min} to {max}"
                    )));
                }
                Ok(Binner::Linear {
                    min: *min,
                    max: *max,
                    n: f64::from(resolution),
                    last: f64::from(resolution - 1),
                })
            }
            Scale::Biex(table) => {
                let n = resolution as usize;
                if BIEX_CHANNELS % n != 0 {
                    return Err(GateError::UnsupportedResolution(resolution));
                }
                let edges = table
                    .values()
                    .iter()
                    .step_by(BIEX_CHANNELS / n)
                    .copied()
                    .collect();
                Ok(Binner::Biex {
                    edges,
                    last: n - 1,
                    table: Arc::clone(table),
                })
            }
        }
    }

    /// Bins on the axis: the gate resolution.
    pub(crate) fn resolution(&self) -> usize {
        match self {
            Binner::Linear { last, .. } => *last as usize + 1,
            Binner::Biex { last, .. } => last + 1,
        }
    }

    /// The bin of an event. Events beyond either end of the axis pile up in
    /// the first and the last bin, as they do on a FlowJo plot.
    #[inline]
    pub(crate) fn event_bin(&self, value: f64) -> u16 {
        match self {
            Binner::Linear { min, max, n, last } => {
                // Same operations in the same order as the rule is written.
                let bin = ((value - min) / (max - min) * n + 0.5).floor();
                if bin.is_nan() {
                    NO_BIN
                } else {
                    bin.clamp(0.0, *last) as u16
                }
            }
            Binner::Biex { edges, last, .. } => {
                if value.is_nan() {
                    return NO_BIN;
                }
                let at_or_below = edges.partition_point(|edge| *edge <= value);
                at_or_below.saturating_sub(1).min(*last) as u16
            }
        }
    }

    /// The bin of a gate vertex or boundary. Unlike an event it is not pulled
    /// onto the axis, so a gate can reach past the ends.
    pub(crate) fn vertex_bin(&self, value: f64) -> Result<i64, GateError> {
        if value.is_nan() {
            return Err(GateError::InvalidGate("a gate coordinate is not a number".into()));
        }
        Ok(match self {
            Binner::Linear { min, max, n, .. } => {
                let bin = ((value - min) / (max - min) * n + 0.5).floor();
                bin.clamp(-VERTEX_BIN_LIMIT, VERTEX_BIN_LIMIT) as i64
            }
            Binner::Biex { edges, .. } => edges.partition_point(|edge| *edge <= value) as i64 - 1,
        })
    }

    /// A data value in the middle of a bin, for reporting a bin as a value:
    /// the value that rounds to the bin on a linear axis, the middle channel
    /// of the bin on a biexponential one.
    pub(crate) fn bin_value(&self, bin: usize) -> f64 {
        match self {
            Binner::Linear { min, max, n, .. } => min + bin as f64 * (max - min) / n,
            Binner::Biex { last, table, .. } => {
                let channels_per_bin = BIEX_CHANNELS / (last + 1);
                table.values()[bin.min(*last) * channels_per_bin + channels_per_bin / 2]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a8() -> BiexSettings {
        BiexSettings {
            pos: 5.0,
            neg: 0.0,
            width_basis: -100.0,
            max_range: 9_999_999.999_999_998,
        }
    }

    #[test]
    fn biex_table_has_the_documented_landmarks() {
        let table = BiexTable::new(a8()).unwrap();
        assert_eq!(table.values().len(), BIEX_CHANNELS + 1);
        assert_eq!(table.zero_channel(), 819);
        assert_eq!(table.values()[819], 0.0);
        assert!((table.values()[0] - -16317.382738450951).abs() < 1e-6);
        assert!((table.values()[4096] - 9986361.69854106).abs() < 1e-3);
        // The mirror below the zero channel.
        assert_eq!(table.values()[818], -table.values()[820]);
    }

    #[test]
    fn channel_floors_and_clamps() {
        let table = BiexTable::new(a8()).unwrap();
        assert_eq!(table.channel(0.0), 819);
        assert_eq!(table.channel(-1e-9), 818);
        assert_eq!(table.channel(f64::NEG_INFINITY), 0);
        assert_eq!(table.channel(f64::INFINITY), 4095);
        assert_eq!(table.channel(table.values()[4096]), 4095);
        assert_eq!(table.channel(table.values()[4095]), 4095);
        assert_eq!(table.channel(table.values()[4094]), 4094);
        assert_eq!(table.channel(f64::NAN), 0);
        let v = table.values()[2000];
        assert_eq!(table.channel(v), 2000);
        assert_eq!(table.value_at(2000.0), v);
        let mid = table.value_at(2000.5);
        assert!(mid > v && mid < table.values()[2001]);
        assert_eq!(table.channel(mid), 2000);
    }

    #[test]
    fn bad_settings_are_errors() {
        for bad in [
            BiexSettings {
                width_basis: 10.0,
                ..a8()
            },
            BiexSettings {
                max_range: 0.0,
                ..a8()
            },
            BiexSettings {
                pos: f64::NAN,
                ..a8()
            },
            BiexSettings { pos: 0.1, ..a8() },
        ] {
            assert!(
                matches!(BiexTable::new(bad), Err(GateError::InvalidScale(_))),
                "{bad:?}"
            );
        }
        assert!(Scale::linear(5.0, 5.0).is_err());
        assert!(Scale::linear(0.0, f64::INFINITY).is_err());
    }

    #[test]
    fn linear_axis_rounds_and_piles_up_at_the_ends() {
        let scale = Scale::linear(0.0, 256.0).unwrap();
        let binner = Binner::new(&scale, 256).unwrap();
        assert_eq!(binner.event_bin(0.49), 0);
        assert_eq!(binner.event_bin(0.5), 1);
        assert_eq!(binner.event_bin(100.4), 100);
        assert_eq!(binner.event_bin(-50.0), 0);
        assert_eq!(binner.event_bin(1e30), 255);
        assert_eq!(binner.event_bin(f64::NAN), NO_BIN);
        assert_eq!(binner.vertex_bin(-50.0).unwrap(), -50);
        assert_eq!(binner.vertex_bin(256.0).unwrap(), 256);
        assert_eq!(binner.vertex_bin(1e300).unwrap(), 1_000_000_000_000);
        assert!(binner.vertex_bin(f64::NAN).is_err());
    }

    #[test]
    fn biex_axis_floors_to_every_sixteenth_channel() {
        let table = Arc::new(BiexTable::new(a8()).unwrap());
        let binner = Binner::new(&Scale::Biex(Arc::clone(&table)), 256).unwrap();
        assert_eq!(binner.resolution(), 256);
        for channel in [0_usize, 15, 16, 819, 2047, 2048, 4095] {
            let value = table.values()[channel];
            assert_eq!(
                usize::from(binner.event_bin(value)),
                channel / 16,
                "channel {channel}"
            );
        }
        assert_eq!(binner.event_bin(f64::INFINITY), 255);
        assert_eq!(binner.vertex_bin(f64::INFINITY).unwrap(), 256);
        assert_eq!(binner.vertex_bin(f64::NEG_INFINITY).unwrap(), -1);
        assert_eq!(binner.event_bin(f64::NEG_INFINITY), 0);
    }

    #[test]
    fn resolution_limits() {
        let linear = Scale::linear(0.0, 1.0).unwrap();
        assert!(matches!(
            Binner::new(&linear, 0),
            Err(GateError::UnsupportedResolution(0))
        ));
        assert!(matches!(
            Binner::new(&linear, 5000),
            Err(GateError::UnsupportedResolution(5000))
        ));
        assert!(Binner::new(&linear, 100).is_ok());
        let biex = Scale::biex(a8()).unwrap();
        assert!(matches!(
            Binner::new(&biex, 100),
            Err(GateError::UnsupportedResolution(100))
        ));
        assert!(Binner::new(&biex, 512).is_ok());
    }
}
