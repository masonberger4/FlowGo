//! The settings of one axis as plain data, and the form FlowJo gives them
//! in a workspace file.
//!
//! A FlowJo `.wsp` file keeps, for every sample, one element per parameter
//! in the Gating-ML transformations namespace, such as
//!
//! ```text
//! <transforms:biex transforms:length="256" transforms:maxRange="262144"
//!                  transforms:neg="0" transforms:width="-10" transforms:pos="4.42">
//!   <data-type:parameter data-type:name="FL1-A" />
//! </transforms:biex>
//! ```
//!
//! [`AxisSettings`] is that element as numbers: which scale, and the
//! parameters of it. It is what a workspace stores for an axis, what an
//! undo step records, and what a [`Scale`] is built from.

use crate::error::GateError;
use crate::gate::{ParameterId, Scales};
use crate::scale::{BiexSettings, Scale};
use crate::transform::{ArcsinhSettings, HyperlogSettings, LogSettings, LogicleSettings};

/// The numbers of a linear axis, as FlowJo writes them on a
/// `transforms:linear` element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearSettings {
    /// `transforms:minRange`, the low end of the axis in data units.
    pub min: f64,
    /// `transforms:maxRange`, the high end of the axis in data units.
    pub max: f64,
    /// `gain`. FlowJo writes 1 unless the cytometer is set to divide linear
    /// values by the `$PnG` keyword. It is kept so a workspace can be written
    /// back unchanged; the axis itself does not use it.
    pub gain: f64,
}

/// How one parameter of one sample is shown: the scale and its parameters,
/// as plain numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum AxisSettings {
    /// A linear axis.
    Linear(LinearSettings),
    /// A logarithmic axis.
    Log(LogSettings),
    /// FlowJo's biexponential axis.
    Biex(BiexSettings),
    /// An inverse hyperbolic sine axis.
    Arcsinh(ArcsinhSettings),
    /// A Logicle axis.
    Logicle(LogicleSettings),
    /// A Hyperlog axis.
    Hyperlog(HyperlogSettings),
}

/// A transform element of a FlowJo workspace: its name and its attributes in
/// FlowJo's order, with the namespace prefixes FlowJo writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WspTransform {
    /// The element name, such as `transforms:biex`.
    pub element: &'static str,
    /// Attribute names and values, such as `("transforms:pos", "4.42")`.
    pub attributes: Vec<(&'static str, String)>,
}

impl AxisSettings {
    /// Checks the settings and builds the scale.
    pub fn scale(&self) -> Result<Scale, GateError> {
        match *self {
            AxisSettings::Linear(LinearSettings { min, max, .. }) => Scale::linear(min, max),
            AxisSettings::Log(settings) => Scale::log(settings),
            AxisSettings::Biex(settings) => Scale::biex(settings),
            AxisSettings::Arcsinh(settings) => Scale::arcsinh(settings),
            AxisSettings::Logicle(settings) => Scale::logicle(settings),
            AxisSettings::Hyperlog(settings) => Scale::hyperlog(settings),
        }
    }

    /// The name of the scale in a FlowJo workspace, without the namespace:
    /// `linear`, `log`, `biex`, `fasinh`, `logicle` or `hyperlog`.
    pub fn wsp_name(&self) -> &'static str {
        match self {
            AxisSettings::Linear(_) => "linear",
            AxisSettings::Log(_) => "log",
            AxisSettings::Biex(_) => "biex",
            AxisSettings::Arcsinh(_) => "fasinh",
            AxisSettings::Logicle(_) => "logicle",
            AxisSettings::Hyperlog(_) => "hyperlog",
        }
    }

    /// Reads a transform element of a FlowJo workspace from its name and its
    /// attributes. Names may carry their namespace prefix (`transforms:biex`,
    /// `transforms:pos`) or not.
    ///
    /// The numbers are read as written and not checked;
    /// [`AxisSettings::scale`] checks them. An element that is not one of the
    /// six scales, such as FlowJo's `miltenyi`, is
    /// [`GateError::UnsupportedScale`].
    ///
    /// Attributes FlowJo writes that do not change the scale are ignored:
    /// `length` (FlowJo's biexponential table has 4096 channels whatever it
    /// says), and `maxRange` and `W` on a `fasinh` element.
    pub fn from_wsp(element: &str, attributes: &[(&str, &str)]) -> Result<AxisSettings, GateError> {
        let name = local_name(element);
        let number = |attribute: &str| -> Result<f64, GateError> {
            let text = attributes
                .iter()
                .find(|(key, _)| local_name(key) == attribute)
                .map(|(_, value)| *value)
                .ok_or_else(|| GateError::InvalidScale(format!("a {name} element has no {attribute}")))?;
            text.trim().parse::<f64>().map_err(|_| {
                GateError::InvalidScale(format!(
                    "{attribute}=\"{text}\" on a {name} element is not a number"
                ))
            })
        };
        let has = |attribute: &str| attributes.iter().any(|(key, _)| local_name(key) == attribute);
        Ok(match name {
            "linear" => AxisSettings::Linear(LinearSettings {
                min: number("minRange")?,
                max: number("maxRange")?,
                gain: if has("gain") { number("gain")? } else { 1.0 },
            }),
            "log" => AxisSettings::Log(LogSettings {
                offset: number("offset")?,
                decades: number("decades")?,
            }),
            "biex" => AxisSettings::Biex(BiexSettings {
                pos: number("pos")?,
                neg: number("neg")?,
                width_basis: number("width")?,
                max_range: number("maxRange")?,
            }),
            "fasinh" => AxisSettings::Arcsinh(ArcsinhSettings {
                t: number("T")?,
                m: number("M")?,
                a: number("A")?,
            }),
            "logicle" => AxisSettings::Logicle(LogicleSettings {
                t: number("T")?,
                w: number("W")?,
                m: number("M")?,
                a: number("A")?,
            }),
            "hyperlog" => AxisSettings::Hyperlog(HyperlogSettings {
                t: number("T")?,
                w: number("W")?,
                m: number("M")?,
                a: number("A")?,
            }),
            other => return Err(GateError::UnsupportedScale(other.to_owned())),
        })
    }

    /// The transform element FlowJo would hold for these settings.
    ///
    /// For `linear`, `log` and `biex` the attributes, their order and the
    /// way numbers are written match elements FlowJo 10.10.1 wrote: reading
    /// such an element and writing it back gives the same text. No `fasinh`,
    /// `logicle` or `hyperlog` element written by FlowJo has been seen, so
    /// for those the attributes are the ones the open-source readers of
    /// FlowJo workspaces expect, and FlowJo may want more.
    pub fn to_wsp(&self) -> WspTransform {
        let n = |value: f64| value.to_string();
        let length = ("transforms:length", "256".to_owned());
        let (element, attributes) = match *self {
            AxisSettings::Linear(LinearSettings { min, max, gain }) => (
                "transforms:linear",
                vec![
                    ("transforms:minRange", n(min)),
                    ("transforms:maxRange", n(max)),
                    ("gain", n(gain)),
                ],
            ),
            AxisSettings::Log(LogSettings { offset, decades }) => (
                "transforms:log",
                vec![
                    ("transforms:offset", n(offset)),
                    ("transforms:decades", n(decades)),
                ],
            ),
            AxisSettings::Biex(BiexSettings {
                pos,
                neg,
                width_basis,
                max_range,
            }) => (
                "transforms:biex",
                vec![
                    length,
                    ("transforms:maxRange", n(max_range)),
                    ("transforms:neg", n(neg)),
                    ("transforms:width", n(width_basis)),
                    ("transforms:pos", n(pos)),
                ],
            ),
            AxisSettings::Arcsinh(ArcsinhSettings { t, m, a }) => (
                "transforms:fasinh",
                vec![
                    length,
                    ("transforms:maxRange", n(t)),
                    ("transforms:T", n(t)),
                    ("transforms:A", n(a)),
                    ("transforms:M", n(m)),
                ],
            ),
            AxisSettings::Logicle(LogicleSettings { t, w, m, a }) => (
                "transforms:logicle",
                vec![
                    length,
                    ("transforms:T", n(t)),
                    ("transforms:W", n(w)),
                    ("transforms:M", n(m)),
                    ("transforms:A", n(a)),
                ],
            ),
            AxisSettings::Hyperlog(HyperlogSettings { t, w, m, a }) => (
                "transforms:hyperlog",
                vec![
                    length,
                    ("transforms:T", n(t)),
                    ("transforms:W", n(w)),
                    ("transforms:M", n(m)),
                    ("transforms:A", n(a)),
                ],
            ),
        };
        WspTransform { element, attributes }
    }
}

impl Scales {
    /// Builds the scales of a sample from the axis settings of its
    /// parameters. Parameters with the same settings share one scale, so the
    /// forty-odd biexponential parameters of a plate file cost one table.
    pub fn from_settings<I>(settings: I) -> Result<Scales, GateError>
    where
        I: IntoIterator<Item = (ParameterId, AxisSettings)>,
    {
        let mut built: Vec<(AxisSettings, Scale)> = Vec::new();
        let mut scales = Scales::new();
        for (parameter, axis) in settings {
            let scale = match built.iter().find(|(known, _)| *known == axis) {
                Some((_, scale)) => scale.clone(),
                None => {
                    let scale = axis.scale()?;
                    built.push((axis, scale.clone()));
                    scale
                }
            };
            scales.set(parameter, scale);
        }
        Ok(scales)
    }
}

/// A name without its namespace prefix.
fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn reads_the_elements_flowjo_writes() {
        let biex = AxisSettings::from_wsp(
            "transforms:biex",
            &[
                ("transforms:length", "256"),
                ("transforms:maxRange", "9999999.999999998"),
                ("transforms:neg", "0"),
                ("transforms:width", "-100"),
                ("transforms:pos", "5"),
            ],
        )
        .unwrap();
        assert_eq!(
            biex,
            AxisSettings::Biex(BiexSettings {
                pos: 5.0,
                neg: 0.0,
                width_basis: -100.0,
                max_range: 9_999_999.999_999_998,
            })
        );
        let linear = AxisSettings::from_wsp(
            "transforms:linear",
            &[
                ("transforms:minRange", "-7260312.308830809"),
                ("transforms:maxRange", "55353247.891644366"),
                ("gain", "1"),
            ],
        )
        .unwrap();
        assert_eq!(
            linear,
            AxisSettings::Linear(LinearSettings {
                min: -7_260_312.308_830_809,
                max: 55_353_247.891_644_366,
                gain: 1.0,
            })
        );
        let log = AxisSettings::from_wsp(
            "transforms:log",
            &[("transforms:offset", "1"), ("transforms:decades", "5")],
        )
        .unwrap();
        assert_eq!(
            log,
            AxisSettings::Log(LogSettings {
                offset: 1.0,
                decades: 5.0,
            })
        );
        // Written back, each is the text it was read from.
        assert_eq!(
            biex.to_wsp(),
            WspTransform {
                element: "transforms:biex",
                attributes: vec![
                    ("transforms:length", "256".into()),
                    ("transforms:maxRange", "9999999.999999998".into()),
                    ("transforms:neg", "0".into()),
                    ("transforms:width", "-100".into()),
                    ("transforms:pos", "5".into()),
                ],
            }
        );
        assert_eq!(
            linear.to_wsp().attributes,
            vec![
                ("transforms:minRange", "-7260312.308830809".to_owned()),
                ("transforms:maxRange", "55353247.891644366".to_owned()),
                ("gain", "1".to_owned()),
            ]
        );
        assert_eq!(
            log.to_wsp().attributes,
            vec![
                ("transforms:offset", "1".to_owned()),
                ("transforms:decades", "5".to_owned()),
            ]
        );
    }

    #[test]
    fn reads_the_gating_ml_scales_with_or_without_prefixes() {
        let attributes = [("T", "262144"), ("W", "0.5"), ("M", "4.5"), ("A", "0")];
        let prefixed = [
            ("transforms:length", "256"),
            ("transforms:T", "262144"),
            ("transforms:W", "0.5"),
            ("transforms:M", "4.5"),
            ("transforms:A", "0"),
        ];
        let logicle = AxisSettings::Logicle(LogicleSettings {
            t: 262_144.0,
            w: 0.5,
            m: 4.5,
            a: 0.0,
        });
        assert_eq!(AxisSettings::from_wsp("logicle", &attributes).unwrap(), logicle);
        assert_eq!(
            AxisSettings::from_wsp("transforms:logicle", &prefixed).unwrap(),
            logicle
        );
        assert_eq!(
            AxisSettings::from_wsp("transforms:hyperlog", &prefixed).unwrap(),
            AxisSettings::Hyperlog(HyperlogSettings {
                t: 262_144.0,
                w: 0.5,
                m: 4.5,
                a: 0.0,
            })
        );
        // FlowJo's fasinh carries length, maxRange and W, which the scale
        // does not use.
        let fasinh = AxisSettings::from_wsp(
            "transforms:fasinh",
            &[
                ("transforms:length", "256"),
                ("transforms:maxRange", "262144"),
                ("transforms:T", "262144"),
                ("transforms:A", "0"),
                ("transforms:M", "5"),
                ("transforms:W", "0.5"),
            ],
        )
        .unwrap();
        assert_eq!(
            fasinh,
            AxisSettings::Arcsinh(ArcsinhSettings {
                t: 262_144.0,
                m: 5.0,
                a: 0.0,
            })
        );
        // Every kind reads back what it writes.
        for settings in [logicle, fasinh] {
            let written = settings.to_wsp();
            let attributes: Vec<(&str, &str)> = written
                .attributes
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            assert_eq!(
                AxisSettings::from_wsp(written.element, &attributes).unwrap(),
                settings
            );
            assert_eq!(local_name(written.element), settings.wsp_name());
        }
    }

    #[test]
    fn bad_elements_are_errors() {
        assert!(matches!(
            AxisSettings::from_wsp("transforms:miltenyi", &[("transforms:length", "256")]),
            Err(GateError::UnsupportedScale(name)) if name == "miltenyi"
        ));
        assert!(matches!(
            AxisSettings::from_wsp("transforms:log", &[("transforms:offset", "1")]),
            Err(GateError::InvalidScale(why)) if why.contains("decades")
        ));
        assert!(matches!(
            AxisSettings::from_wsp(
                "transforms:log",
                &[("transforms:offset", "one"), ("transforms:decades", "5")]
            ),
            Err(GateError::InvalidScale(why)) if why.contains("one")
        ));
        // Read as written, checked when built.
        let zero_offset = AxisSettings::from_wsp(
            "transforms:log",
            &[("transforms:offset", "0"), ("transforms:decades", "5")],
        )
        .unwrap();
        assert!(matches!(zero_offset.scale(), Err(GateError::InvalidScale(_))));
    }

    #[test]
    fn a_scale_gives_back_its_settings() {
        let all = [
            AxisSettings::Linear(LinearSettings {
                min: -10.0,
                max: 262_144.0,
                gain: 1.0,
            }),
            AxisSettings::Log(LogSettings {
                offset: 1.0,
                decades: 5.0,
            }),
            AxisSettings::Biex(BiexSettings {
                pos: 4.33,
                neg: 0.0,
                width_basis: -10.0,
                max_range: 214_748.0,
            }),
            AxisSettings::Arcsinh(ArcsinhSettings {
                t: 262_144.0,
                m: 4.5,
                a: 0.5,
            }),
            AxisSettings::Logicle(LogicleSettings {
                t: 262_144.0,
                w: 0.5,
                m: 4.5,
                a: 0.0,
            }),
            AxisSettings::Hyperlog(HyperlogSettings {
                t: 214_748.0,
                w: 0.5,
                m: 4.33,
                a: 0.0,
            }),
        ];
        for settings in all {
            let scale = settings.scale().unwrap();
            assert_eq!(scale.settings(), settings);
            // Built again from its settings, a scale is equal to itself.
            assert_eq!(scale.settings().scale().unwrap(), scale);
            // Positions and values undo each other, on and off the axis.
            for position in [-0.1, 0.0, 0.3, 0.77, 1.0, 1.2] {
                let value = scale.value_at(position);
                assert!(
                    (scale.position(value) - position).abs() < 1e-9,
                    "{settings:?} at {position}"
                );
            }
        }
    }

    #[test]
    fn scales_of_a_sample_share_equal_settings() {
        let biex = AxisSettings::Biex(BiexSettings {
            pos: 5.0,
            neg: 0.0,
            width_basis: -100.0,
            max_range: 1.0e7,
        });
        let log = AxisSettings::Log(LogSettings {
            offset: 1.0,
            decades: 5.0,
        });
        let scales = Scales::from_settings([(0, biex), (1, log), (2, biex)]).unwrap();
        let (Some(Scale::Biex(first)), Some(Scale::Biex(second))) = (scales.get(0), scales.get(2)) else {
            panic!("parameters 0 and 2 are biexponential");
        };
        assert!(Arc::ptr_eq(first, second));
        assert_eq!(scales.get(1).unwrap().settings(), log);
        assert!(scales.get(3).is_none());

        let bad = AxisSettings::Log(LogSettings {
            offset: -1.0,
            decades: 5.0,
        });
        assert!(Scales::from_settings([(0, biex), (1, bad)]).is_err());
    }
}
