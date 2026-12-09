//! Turning stored channel values into scale values.
//!
//! The reader hands out values exactly as stored. Analysis works on *scale
//! values*: a log-amplified integer channel is decoded with `$PnE`, and a
//! linear channel is divided by its gain `$PnG`. FlowJo adds one more step, a
//! per-cytometer divisor, which matters for matching its numbers.

use crate::file::{Amplification, Parameter};
use crate::layout::DataType;

/// The conversion from a stored value to a scale value for one parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChannelScale {
    /// `scale = stored / divisor`.
    Linear {
        /// Gain and any cytometer rescale, multiplied together.
        divisor: f64,
    },
    /// `scale = offset * 10^(decades * stored / range) / divisor`.
    Log {
        /// Decades covered by the stored range.
        decades: f64,
        /// Scale value of channel 0.
        offset: f64,
        /// `$PnR`.
        range: f64,
        /// Cytometer rescale.
        divisor: f64,
    },
}

impl ChannelScale {
    /// The conversion the FCS standard defines for this parameter.
    ///
    /// Floating-point data is already on its final scale apart from gain, so
    /// `$PnE` is honored only for integer and ASCII data.
    pub fn standard(parameter: &Parameter) -> ChannelScale {
        let stored_as_channels = matches!(parameter.data_type, DataType::Integer | DataType::Ascii);
        match parameter.amplification {
            Amplification::Log { decades, offset } if stored_as_channels && parameter.range > 0.0 => {
                ChannelScale::Log {
                    decades,
                    offset,
                    range: parameter.range,
                    divisor: 1.0,
                }
            }
            _ => ChannelScale::Linear {
                divisor: parameter.gain,
            },
        }
    }

    /// Adds a further divisor, such as [`flowjo_rescale`].
    pub fn rescaled(self, by: f64) -> ChannelScale {
        let by = if by.is_finite() && by > 0.0 { by } else { 1.0 };
        match self {
            ChannelScale::Linear { divisor } => ChannelScale::Linear {
                divisor: divisor * by,
            },
            ChannelScale::Log {
                decades,
                offset,
                range,
                divisor,
            } => ChannelScale::Log {
                decades,
                offset,
                range,
                divisor: divisor * by,
            },
        }
    }

    /// Converts one stored value.
    #[inline]
    pub fn apply(&self, stored: f64) -> f64 {
        match *self {
            ChannelScale::Linear { divisor } => stored / divisor,
            ChannelScale::Log {
                decades,
                offset,
                range,
                divisor,
            } => offset * 10f64.powf(decades * stored / range) / divisor,
        }
    }
}

/// The divisor FlowJo applies to values from a cytometer, by its `$CYT` name.
///
/// FlowJo keeps per-cytometer preferences and saves them in each workspace as
/// a `<Cytometer>` element with `linearRescale` and `logRescale` attributes.
/// Gate coordinates and statistics in the workspace are in rescaled units.
///
/// Known values, each read from a workspace FlowJo 10.10.1 wrote:
///
/// | `$CYT` | Instrument | Rescale |
/// |---|---|---|
/// | `YETI` | Bio-Rad ZE5 | 10000 |
/// | `FACSDiscover A8` | BD FACSDiscover A8 | 1 |
///
/// Any other name returns 1. When a workspace is imported, its own
/// `<Cytometer>` element is the authority, not this table.
pub fn flowjo_rescale(cytometer: &str) -> f64 {
    let name = cytometer.trim();
    if name.eq_ignore_ascii_case("YETI") {
        10_000.0
    } else {
        1.0
    }
}

/// A stored value in FlowJo's rescaled units, computed the way FlowJo
/// computes it.
///
/// FlowJo applies a cytometer's rescale in single precision: it rounds the
/// stored value to `f32` and multiplies by the `f32` nearest to
/// `1 / rescale`. The result differs from an exact division in the eighth
/// significant digit. That is enough to move an event sitting on a channel
/// boundary into the next channel, so anything that must match FlowJo's
/// counts and statistics should take its values from this function, not
/// from [`ChannelScale::rescaled`].
///
/// Recovered from the geometric means FlowJo 10.10.1 stored for two Bio-Rad
/// ZE5 plates (rescale 10000): with this rule all 192 agree, with an exact
/// division 11 are off in the seventh digit. Not checked for any other
/// rescale. A rescale of 1, or one that is not a positive number, returns
/// the value unchanged.
pub fn flowjo_value(stored: f64, rescale: f64) -> f64 {
    if rescale == 1.0 || !rescale.is_finite() || rescale <= 0.0 {
        stored
    } else {
        f64::from(stored as f32 * (1.0 / rescale) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameter(data_type: DataType, amplification: Amplification, gain: f64, range: f64) -> Parameter {
        Parameter {
            number: 1,
            name: "X".into(),
            label: None,
            data_type,
            bits: 32,
            range,
            amplification,
            gain,
        }
    }

    #[test]
    fn linear_uses_gain() {
        let p = parameter(DataType::Integer, Amplification::Linear, 4.0, 1024.0);
        assert_eq!(ChannelScale::standard(&p).apply(512.0), 128.0);
    }

    #[test]
    fn log_decodes_channels() {
        let amp = Amplification::Log {
            decades: 4.0,
            offset: 1.0,
        };
        let s = ChannelScale::standard(&parameter(DataType::Integer, amp, 1.0, 1024.0));
        assert_eq!(s.apply(0.0), 1.0);
        assert!((s.apply(1024.0) - 10_000.0).abs() < 1e-9);
        assert!((s.apply(256.0) - 10.0).abs() < 1e-12);
        // Floats are never log-decoded.
        let f = ChannelScale::standard(&parameter(DataType::Float, amp, 1.0, 1024.0));
        assert_eq!(f.apply(256.0), 256.0);
    }

    #[test]
    fn flowjo_divisor_for_ze5() {
        assert_eq!(flowjo_rescale("YETI"), 10_000.0);
        assert_eq!(flowjo_rescale(" yeti "), 10_000.0);
        assert_eq!(flowjo_rescale("FACSDiscover A8"), 1.0);
        let p = parameter(DataType::Integer, Amplification::Linear, 1.0, 2_147_483_647.0);
        let s = ChannelScale::standard(&p).rescaled(flowjo_rescale("YETI"));
        assert_eq!(s.apply(2_147_480_000.0), 214_748.0);
        assert_eq!(ChannelScale::standard(&p).rescaled(f64::NAN).apply(5.0), 5.0);
    }

    #[test]
    fn flowjo_rescales_in_single_precision() {
        // Reference values: numpy's float32(raw) * float32(0.0001).
        assert_eq!(flowjo_value(123_456_789.0, 10_000.0), 12_345.678_710_937_5);
        assert_eq!(flowjo_value(2_147_483_647.0, 10_000.0), 214_748.359_375);
        assert_eq!(flowjo_value(5.0, 10_000.0), 0.000_499_999_965_541_064_7);
        assert_ne!(flowjo_value(123_456_789.0, 10_000.0), 123_456_789.0 / 10_000.0);
        // No rescale leaves the value alone, digit for digit.
        assert_eq!(flowjo_value(123_456_789.0, 1.0), 123_456_789.0);
        assert_eq!(flowjo_value(7.0, f64::NAN), 7.0);
        assert_eq!(flowjo_value(7.0, 0.0), 7.0);
    }
}
