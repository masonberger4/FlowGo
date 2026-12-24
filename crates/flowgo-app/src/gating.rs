//! Gates, axis scales and statistics as the interface sends and receives
//! them.
//!
//! The gating engine (`flowgo-gate`) and the stored model
//! (`flowgo-analysis`) hold gates and scales as Rust types. This module is
//! their JSON form, with the checks that belong to a request from outside.
//!
//! A parameter is named by its position in the sample here, as on a plot's
//! axis. The workspace stores a gate by its parameters' names
//! ([`flowgo_analysis::NamedRule`]); the session translates.

use flowgo_gate::{
    ArcsinhSettings, AxisSettings, BiexSettings, Gate, GateError, HyperlogSettings, Interval, LogSettings,
    LogicleSettings, PopulationId, Rule, Scale, Shape, StatRequest, Statistic,
};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::session::WorkspaceState;

/// How the names of scatter parameters start.
const SCATTER: [&str; 3] = ["FSC", "SSC", "LIGHTLOSS"];

/// An axis scale and its settings. The fields are the ones FlowJo writes on
/// the matching transform element of a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScaleSpec {
    /// A linear axis from `min` to `max`.
    Linear {
        /// The data value at the low end.
        min: f64,
        /// The data value at the top.
        max: f64,
    },
    /// A logarithmic axis that starts at `offset` and covers `decades`.
    Log {
        /// The data value at the low end, above zero.
        offset: f64,
        /// The decades from the low end to the top.
        decades: f64,
    },
    /// FlowJo's biexponential axis.
    Biex {
        /// The positive decades.
        pos: f64,
        /// The extra negative decades.
        neg: f64,
        /// The width basis, a negative number such as -10 or -100.
        width_basis: f64,
        /// The data value at the top.
        max_range: f64,
    },
    /// An inverse hyperbolic sine axis.
    Arcsinh {
        /// The data value at the top.
        t: f64,
        /// The decades the axis would cover as a log axis.
        m: f64,
        /// The extra negative decades.
        a: f64,
    },
    /// A Logicle axis.
    Logicle {
        /// The data value at the top.
        t: f64,
        /// The decades of the linear part.
        w: f64,
        /// The decades the axis covers.
        m: f64,
        /// The extra negative decades.
        a: f64,
    },
    /// A Hyperlog axis.
    Hyperlog {
        /// The data value at the top.
        t: f64,
        /// The decades of the linear part.
        w: f64,
        /// The decades the axis covers.
        m: f64,
        /// The extra negative decades.
        a: f64,
    },
}

impl ScaleSpec {
    /// The settings of a scale.
    pub fn of(scale: &Scale) -> Result<ScaleSpec, AppError> {
        Ok(match scale.settings() {
            AxisSettings::Linear(s) => ScaleSpec::Linear {
                min: s.min,
                max: s.max,
            },
            AxisSettings::Log(s) => ScaleSpec::Log {
                offset: s.offset,
                decades: s.decades,
            },
            AxisSettings::Biex(s) => ScaleSpec::Biex {
                pos: s.pos,
                neg: s.neg,
                width_basis: s.width_basis,
                max_range: s.max_range,
            },
            AxisSettings::Arcsinh(s) => ScaleSpec::Arcsinh {
                t: s.t,
                m: s.m,
                a: s.a,
            },
            AxisSettings::Logicle(s) => ScaleSpec::Logicle {
                t: s.t,
                w: s.w,
                m: s.m,
                a: s.a,
            },
            AxisSettings::Hyperlog(s) => ScaleSpec::Hyperlog {
                t: s.t,
                w: s.w,
                m: s.m,
                a: s.a,
            },
            _ => return Err(AppError::internal("This FlowGo cannot describe that axis scale.")),
        })
    }

    /// The scale with these settings.
    pub fn scale(&self) -> Result<Scale, AppError> {
        let scale = match *self {
            ScaleSpec::Linear { min, max } => Scale::linear(min, max),
            ScaleSpec::Log { offset, decades } => Scale::log(LogSettings { offset, decades }),
            ScaleSpec::Biex {
                pos,
                neg,
                width_basis,
                max_range,
            } => Scale::biex(BiexSettings {
                pos,
                neg,
                width_basis,
                max_range,
            }),
            ScaleSpec::Arcsinh { t, m, a } => Scale::arcsinh(ArcsinhSettings { t, m, a }),
            ScaleSpec::Logicle { t, w, m, a } => Scale::logicle(LogicleSettings { t, w, m, a }),
            ScaleSpec::Hyperlog { t, w, m, a } => Scale::hyperlog(HyperlogSettings { t, w, m, a }),
        };
        scale.map_err(|e| AppError::invalid(format!("That axis scale cannot be used: {e}.")))
    }

    /// The scale a parameter is shown on until one is chosen for it.
    ///
    /// `range` is the parameter's `$PnR` in data units, which is after the
    /// cytometer's rescale. The rule gives what FlowJo 10.10.1 wrote into
    /// workspaces of the two cytometers FlowGo was built on:
    ///
    /// * BD FACSDiscover A8: the scatter and light-loss parameters and
    ///   everything that is not an area or a height linear from zero; other
    ///   heights (`-H`) on a log axis from 1 over five decades; other areas
    ///   (`-A`) biexponential with width basis -100, up to 10 million with
    ///   five positive decades, except the imaging areas (`Img…`), which
    ///   keep their own range.
    /// * Any other cytometer: time and the scatter parameters linear from
    ///   zero, everything else biexponential with width basis -10.
    ///
    /// Where the rule does not name them, the positive decades of a
    /// biexponential axis are the decades of its range less one, as in
    /// every one of those workspaces. A parameter whose range is 65,536 or
    /// less is shown linear, since such data is channel numbers.
    ///
    /// Not checked against FlowJo: what FlowJo itself picks for a cytometer
    /// it has no rules for. Known to differ: in those workspaces the A8's
    /// scatter areas are linear over a range that was set for the plate
    /// (FSC-A from about -7 million to 55 million), where this gives zero
    /// to `$PnR`. The session fits those axes to the events of the plate.
    pub fn default_for(name: &str, range: f64, cytometer: Option<&str>) -> ScaleSpec {
        // FlowJo keeps the whole part of a rescaled range: 214748 on the ZE5.
        let range = if range.is_finite() && range >= 1.0 {
            range.floor()
        } else {
            262_144.0
        };
        let linear = ScaleSpec::Linear { min: 0.0, max: range };
        let biex = |width_basis: f64| ScaleSpec::Biex {
            pos: range.log10() - 1.0,
            neg: 0.0,
            width_basis,
            max_range: range,
        };
        let upper = name.trim().to_ascii_uppercase();
        let scatter = SCATTER.iter().any(|prefix| upper.starts_with(prefix));
        if upper == "TIME" || scatter {
            return linear;
        }
        if cytometer.is_some_and(|c| c.trim().eq_ignore_ascii_case("FACSDiscover A8")) {
            return if upper.ends_with("-H") {
                ScaleSpec::Log {
                    offset: 1.0,
                    decades: 5.0,
                }
            } else if upper.starts_with("IMG") && upper.ends_with("-A") && range > 65_536.0 {
                biex(-100.0)
            } else if upper.ends_with("-A") {
                // The number FlowJo writes for ten million.
                ScaleSpec::Biex {
                    pos: 5.0,
                    neg: 0.0,
                    width_basis: -100.0,
                    max_range: 9_999_999.999_999_998,
                }
            } else {
                linear
            };
        }
        if range <= 65_536.0 {
            return linear;
        }
        biex(-10.0)
    }

    /// Whether this default of the parameter `name` is a scatter axis that
    /// ends far beyond any event: the A8 gives its scatter areas a range of
    /// 2^31, and cells lie in the first few percent of it.
    pub(crate) fn is_beyond_events(&self, name: &str) -> bool {
        let upper = name.trim().to_ascii_uppercase();
        let scatter = SCATTER.iter().any(|prefix| upper.starts_with(prefix));
        scatter && matches!(self, ScaleSpec::Linear { max, .. } if *max > 16_777_216.0)
    }
}

fn yes() -> bool {
    true
}

/// The part of an axis inside a rectangle or range gate.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Span {
    /// The low end in data units, or nothing for no lower limit.
    #[serde(default)]
    pub min: Option<f64>,
    /// The upper end in data units, or nothing for no upper limit.
    #[serde(default)]
    pub max: Option<f64>,
    /// Whether events in the upper end's own bin are inside. True unless
    /// said otherwise; false on the low side of a quadrant's split.
    #[serde(default = "yes")]
    pub max_inclusive: bool,
}

impl Span {
    fn of(interval: &Interval) -> Span {
        Span {
            min: interval.min,
            max: interval.max,
            max_inclusive: interval.max_inclusive,
        }
    }

    fn interval(&self) -> Result<Interval, AppError> {
        let finite = |end: Option<f64>| end.is_none_or(f64::is_finite);
        if !finite(self.min) || !finite(self.max) {
            return Err(AppError::invalid("A gate's edge must be a number."));
        }
        // The two ends may come in either order, as they do from a drag.
        let (min, max) = match (self.min, self.max) {
            (Some(a), Some(b)) if a > b => (Some(b), Some(a)),
            ends => ends,
        };
        Ok(Interval {
            min,
            max,
            max_inclusive: self.max_inclusive,
        })
    }
}

/// The outline of a gate. `x` and `y` are positions of parameters in the
/// sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GateSpec {
    /// A polygon, with its corners in data units.
    Polygon {
        /// The parameter on the x axis.
        x: usize,
        /// The parameter on the y axis.
        y: usize,
        /// The corners, each `[x, y]`.
        vertices: Vec<[f64; 2]>,
    },
    /// A rectangle, in data units. A side without a limit runs to the end
    /// of the axis and beyond, which is how a quadrant is stored.
    Rectangle {
        /// The parameter on the x axis.
        x: usize,
        /// The parameter on the y axis.
        y: usize,
        /// The part of the x axis inside.
        x_range: Span,
        /// The part of the y axis inside.
        y_range: Span,
    },
    /// An ellipse: the points whose distances to the two foci add up to no
    /// more than `distance`. Unlike the other outlines it is in grid units,
    /// 0 to 256 along each axis as drawn, which is how FlowJo stores one.
    Ellipse {
        /// The parameter on the x axis.
        x: usize,
        /// The parameter on the y axis.
        y: usize,
        /// The two foci, each `[x, y]`.
        foci: [[f64; 2]; 2],
        /// Twice the semi-major axis.
        distance: f64,
    },
    /// A range on one parameter, as drawn on a histogram.
    Range {
        /// The parameter.
        x: usize,
        /// The part of the axis inside.
        range: Span,
    },
    /// Four quadrants around a split point. Only for adding gates: it is
    /// stored as four rectangles.
    Quadrant {
        /// The parameter on the x axis.
        x: usize,
        /// The parameter on the y axis.
        y: usize,
        /// The split point, `[x, y]` in data units.
        split: [f64; 2],
    },
    /// Two halves split across parameter `x` at `split`. Only for adding
    /// gates: it is stored as two range gates on a histogram (`y` is none),
    /// or as two rectangles open along `y` on a plot of two parameters, as
    /// FlowJo's bisector tool makes two adjacent range gates.
    Bisector {
        /// The parameter that is split.
        x: usize,
        /// The plot's other parameter, if it has one.
        #[serde(default)]
        y: Option<usize>,
        /// Where the halves meet, in data units of `x`.
        split: f64,
    },
}

impl GateSpec {
    /// The outline of a stored gate.
    pub fn of(shape: &Shape) -> GateSpec {
        match shape {
            Shape::Polygon { x, y, vertices } => GateSpec::Polygon {
                x: *x,
                y: *y,
                vertices: vertices.clone(),
            },
            Shape::Rectangle {
                x,
                y,
                x_range,
                y_range,
            } => GateSpec::Rectangle {
                x: *x,
                y: *y,
                x_range: Span::of(x_range),
                y_range: Span::of(y_range),
            },
            Shape::Range { parameter, range } => GateSpec::Range {
                x: *parameter,
                range: Span::of(range),
            },
            Shape::Ellipse { x, y, foci, distance } => GateSpec::Ellipse {
                x: *x,
                y: *y,
                foci: *foci,
                distance: *distance,
            },
        }
    }

    /// The outline for the gating engine.
    pub fn shape(&self) -> Result<Shape, AppError> {
        let numbers = |values: &[f64]| {
            if values.iter().all(|v| v.is_finite()) {
                Ok(())
            } else {
                Err(AppError::invalid("A gate's outline must be made of numbers."))
            }
        };
        Ok(match self {
            GateSpec::Polygon { x, y, vertices } => {
                numbers(vertices.as_flattened())?;
                if vertices.len() < 3 {
                    return Err(AppError::invalid("A polygon gate needs at least three corners."));
                }
                Shape::Polygon {
                    x: *x,
                    y: *y,
                    vertices: vertices.clone(),
                }
            }
            GateSpec::Rectangle {
                x,
                y,
                x_range,
                y_range,
            } => Shape::Rectangle {
                x: *x,
                y: *y,
                x_range: x_range.interval()?,
                y_range: y_range.interval()?,
            },
            GateSpec::Ellipse { x, y, foci, distance } => {
                numbers(foci.as_flattened())?;
                numbers(&[*distance])?;
                Shape::Ellipse {
                    x: *x,
                    y: *y,
                    foci: *foci,
                    distance: *distance,
                }
            }
            GateSpec::Range { x, range } => Shape::Range {
                parameter: *x,
                range: range.interval()?,
            },
            GateSpec::Quadrant { .. } => {
                return Err(AppError::invalid(
                    "Quadrants are four gates. Change each one, or add them together.",
                ));
            }
            GateSpec::Bisector { .. } => {
                return Err(AppError::invalid(
                    "A bisector is two gates. Change each one, or add them together.",
                ));
            }
        })
    }

    /// The parameters the outline is on.
    pub fn parameters(&self) -> (usize, Option<usize>) {
        match self {
            GateSpec::Polygon { x, y, .. }
            | GateSpec::Rectangle { x, y, .. }
            | GateSpec::Ellipse { x, y, .. }
            | GateSpec::Quadrant { x, y, .. } => (*x, Some(*y)),
            GateSpec::Range { x, .. } => (*x, None),
            GateSpec::Bisector { x, y, .. } => (*x, *y),
        }
    }
}

/// The kind of a population's rule, as the interface names it.
pub fn rule_kind(rule: &Rule) -> &'static str {
    match rule {
        Rule::Gate(gate) => match gate.shape {
            Shape::Polygon { .. } => "polygon",
            Shape::Rectangle { .. } => "rectangle",
            Shape::Range { .. } => "range",
            Shape::Ellipse { .. } => "ellipse",
        },
        Rule::Not(_) => "not",
        Rule::And(_) => "and",
        Rule::Or(_) => "or",
    }
}

/// The populations a boolean rule combines.
pub fn rule_operands(rule: &Rule) -> Vec<u64> {
    match rule {
        Rule::Gate(_) => Vec::new(),
        Rule::Not(id) => vec![id.0],
        Rule::And(ids) | Rule::Or(ids) => ids.iter().map(|id| id.0).collect(),
    }
}

/// One population of a sample's gating tree, with its count.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PopulationRow {
    /// The population's id, which never changes.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// The population it is gated from, or nothing for all events.
    pub parent: Option<u64>,
    /// `polygon`, `rectangle`, `ellipse`, `range`, `not`, `and` or `or`.
    pub kind: &'static str,
    /// The gate's outline on this sample's parameters. Nothing for a
    /// boolean rule, and for a gate on a parameter the sample lacks.
    pub gate: Option<GateSpec>,
    /// True when the gate selects the events outside its outline.
    pub inverted: bool,
    /// The names of the gate's parameters.
    pub parameters: Vec<String>,
    /// The populations a boolean rule combines.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub operands: Vec<u64>,
    /// The events in the population. Nothing when it cannot be evaluated
    /// on this sample.
    pub count: Option<u64>,
    /// The count as a percentage of the parent's.
    pub of_parent: Option<f64>,
    /// The count as a percentage of the sample's events.
    pub of_total: Option<f64>,
    /// Why the population cannot be evaluated on this sample.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// True when an automatic gate made it, so that `math.gate` can say why
    /// it is where it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// True when it was copied here from another sample, a group or a
    /// template: `math.gate` says from where, and the rule behind it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub copied: bool,
}

/// A sample's gating tree with its counts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TreeReply {
    /// The sample.
    pub sample: u64,
    /// The sample's events.
    pub events: u64,
    /// The workspace's revision the tree was read at.
    pub revision: u64,
    /// Why there are no counts, when the sample's events cannot be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The populations in the order they were made, so a parent always
    /// comes before its children.
    pub populations: Vec<PopulationRow>,
}

/// What an edit of gates or scales did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GateReport {
    /// False when there was nothing to do.
    pub done: bool,
    /// The step's label, as Undo shows it.
    pub label: Option<String>,
    /// The populations the step made, in order.
    pub ids: Vec<u64>,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// One parameter of a sample with the scale it is shown on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScaleRow {
    /// The parameter's position in the sample.
    pub index: usize,
    /// The parameter's short name.
    pub name: String,
    /// The parameter's longer label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The scale.
    pub scale: ScaleSpec,
    /// True when the scale is stored for this sample, false when it is
    /// FlowGo's default for the parameter.
    pub stored: bool,
    /// True for a compensated, unmixed or derived parameter: one whose
    /// value for an event has math to show (`math.event`).
    pub calculated: bool,
}

/// One statistic the interface asks for.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StatSpec {
    /// The population, or nothing for all events of the sample.
    #[serde(default)]
    pub population: Option<u64>,
    /// `count`, `freq_parent`, `freq_grandparent`, `freq_total`, `freq_of`,
    /// `mean`, `geometric_mean`, `median`, `percentile`, `mode`, `sd`,
    /// `cv`, `robust_sd`, `robust_cv`, `mad` or `mad_percent`.
    pub stat: String,
    /// The parameter's position, for a statistic of a parameter.
    #[serde(default)]
    pub parameter: Option<usize>,
    /// The percentile, 0 to 100, for `percentile`.
    #[serde(default)]
    pub percentile: Option<f64>,
    /// The other population, for `freq_of`.
    #[serde(default)]
    pub of: Option<u64>,
}

impl StatSpec {
    /// The request for the gating engine.
    pub fn request(&self) -> Result<StatRequest, AppError> {
        let parameter = || {
            self.parameter
                .ok_or_else(|| AppError::invalid(format!("The statistic {} needs a parameter.", self.stat)))
        };
        let statistic = match self.stat.as_str() {
            "count" => Statistic::Count,
            "freq_parent" => Statistic::FreqOfParent,
            "freq_grandparent" => Statistic::FreqOfGrandparent,
            "freq_total" => Statistic::FreqOfTotal,
            "freq_of" => Statistic::FreqOf(PopulationId(self.of.ok_or_else(|| {
                AppError::invalid("The statistic freq_of needs a population to compare with.")
            })?)),
            "mean" => Statistic::Mean(parameter()?),
            "geometric_mean" => Statistic::GeometricMean(parameter()?),
            "median" => Statistic::Median(parameter()?),
            "percentile" => {
                let percentile = self
                    .percentile
                    .filter(|p| (0.0..=100.0).contains(p))
                    .ok_or_else(|| AppError::invalid("A percentile is a number from 0 to 100."))?;
                Statistic::Percentile(parameter()?, percentile)
            }
            "mode" => Statistic::Mode(parameter()?),
            "sd" => Statistic::Sd(parameter()?),
            "cv" => Statistic::Cv(parameter()?),
            "robust_sd" => Statistic::RobustSd(parameter()?),
            "robust_cv" => Statistic::RobustCv(parameter()?),
            "mad" => Statistic::MedianAbsDev(parameter()?),
            "mad_percent" => Statistic::MedianAbsDevPercent(parameter()?),
            other => {
                return Err(AppError::invalid(format!(
                    "FlowGo has no statistic named {other}."
                )));
            }
        };
        Ok(StatRequest {
            population: self.population.map(PopulationId),
            statistic,
        })
    }
}

/// Puts a new outline on a stored gate, keeping its grid and whether it is
/// inverted.
pub fn reshaped(old: &Rule, shape: Shape) -> Result<Gate, AppError> {
    match old {
        Rule::Gate(gate) => Ok(Gate {
            shape,
            resolution: gate.resolution,
            inverted: gate.inverted,
        }),
        _ => Err(AppError::invalid(
            "That population is a combination of others and has no outline to change.",
        )),
    }
}

impl From<GateError> for AppError {
    fn from(error: GateError) -> AppError {
        AppError::new("gating", format!("The gates could not be evaluated: {error}."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_scales_follow_the_cytometer() {
        // The A8: every area and height has a range of 2^31 or 65,536.
        let a8 = Some("FACSDiscover A8");
        let big = 2_147_483_648.0;
        assert_eq!(
            ScaleSpec::default_for("V1 (420)-A", big, a8),
            ScaleSpec::Biex {
                pos: 5.0,
                neg: 0.0,
                width_basis: -100.0,
                max_range: 9_999_999.999_999_998
            }
        );
        let ScaleSpec::Biex {
            pos,
            width_basis,
            max_range,
            ..
        } = ScaleSpec::default_for("ImgB1 (535)-A", big, a8)
        else {
            panic!("the A8's imaging areas are biexponential");
        };
        assert!((pos - 8.331_929_865_6).abs() < 1e-9 && width_basis == -100.0 && max_range == big);
        // The A8's heights have a range of 65,536.
        assert_eq!(
            ScaleSpec::default_for("V1 (420)-H", 65_536.0, a8),
            ScaleSpec::Log {
                offset: 1.0,
                decades: 5.0
            }
        );
        for name in [
            "FSC-A",
            "SSC (Violet)-A",
            "LightLoss (Imaging)-A",
            "Time",
            "SpectralEventWidth",
        ] {
            assert_eq!(
                ScaleSpec::default_for(name, big, a8),
                ScaleSpec::Linear { min: 0.0, max: big },
                "{name}"
            );
        }

        // The ZE5, after its rescale of 10000.
        let ze5 = Some("YETI");
        assert_eq!(
            ScaleSpec::default_for("FSC 488/10-A", 214_748.364_8, ze5),
            ScaleSpec::Linear {
                min: 0.0,
                max: 214_748.0
            }
        );
        let ScaleSpec::Biex {
            pos,
            max_range,
            width_basis,
            ..
        } = ScaleSpec::default_for("525/35 488nm-A", 214_748.364_8, ze5)
        else {
            panic!("fluorescence is biexponential");
        };
        assert!((pos - 4.331_929_127_8).abs() < 1e-9 && max_range == 214_748.0 && width_basis == -10.0);
        assert!(matches!(
            ScaleSpec::default_for("FL1-H", 1_024.0, None),
            ScaleSpec::Linear { .. }
        ));
        // Every default can be built, also for a range that is no number.
        for range in [f64::NAN, 0.0, 0.5, 70_000.0, 1e12] {
            for name in ["X", "B1-A", "B1-H", "ImgB1-A"] {
                assert!(
                    ScaleSpec::default_for(name, range, a8).scale().is_ok(),
                    "{name} {range}"
                );
                assert!(
                    ScaleSpec::default_for(name, range, None).scale().is_ok(),
                    "{name} {range}"
                );
            }
        }
    }

    #[test]
    fn every_scale_goes_to_json_and_back() {
        let specs = [
            ScaleSpec::Linear {
                min: -5.0,
                max: 100.0,
            },
            ScaleSpec::Log {
                offset: 1.0,
                decades: 5.0,
            },
            ScaleSpec::default_for("B1-A", 2_147_483_648.0, Some("FACSDiscover A8")),
            ScaleSpec::Arcsinh {
                t: 262_144.0,
                m: 4.5,
                a: 0.0,
            },
            ScaleSpec::Logicle {
                t: 262_144.0,
                w: 0.5,
                m: 4.5,
                a: 0.0,
            },
            ScaleSpec::Hyperlog {
                t: 262_144.0,
                w: 0.5,
                m: 4.5,
                a: 0.0,
            },
        ];
        for spec in specs {
            let scale = spec.scale().unwrap();
            assert_eq!(ScaleSpec::of(&scale).unwrap(), spec);
            let json = serde_json::to_value(spec).unwrap();
            assert_eq!(serde_json::from_value::<ScaleSpec>(json).unwrap(), spec);
        }
        assert_eq!(
            serde_json::to_value(ScaleSpec::Linear { min: 0.0, max: 1.0 }).unwrap(),
            serde_json::json!({"type": "linear", "min": 0.0, "max": 1.0})
        );
        assert!(ScaleSpec::Linear { min: 1.0, max: 1.0 }.scale().is_err());
    }

    #[test]
    fn outlines_go_to_the_engine_and_back() {
        let specs = [
            GateSpec::Polygon {
                x: 0,
                y: 1,
                vertices: vec![[1.0, 2.0], [3.0, 4.0], [5.0, 1.0]],
            },
            GateSpec::Rectangle {
                x: 2,
                y: 3,
                x_range: Span {
                    min: Some(1.0),
                    max: Some(2.0),
                    max_inclusive: true,
                },
                y_range: Span {
                    min: None,
                    max: Some(9.0),
                    max_inclusive: false,
                },
            },
            GateSpec::Ellipse {
                x: 0,
                y: 1,
                foci: [[100.0, 100.0], [140.0, 120.0]],
                distance: 80.0,
            },
            GateSpec::Range {
                x: 4,
                range: Span {
                    min: Some(10.0),
                    max: None,
                    max_inclusive: true,
                },
            },
        ];
        for spec in specs {
            assert_eq!(GateSpec::of(&spec.shape().unwrap()), spec);
        }
        // A drag from right to left is the same rectangle.
        let dragged: GateSpec = serde_json::from_value(
            serde_json::json!({"type": "range", "x": 0, "range": {"min": 9.0, "max": 2.0}}),
        )
        .unwrap();
        assert_eq!(
            dragged.shape().unwrap(),
            Shape::Range {
                parameter: 0,
                range: Interval::closed(2.0, 9.0)
            }
        );
        let two = GateSpec::Polygon {
            x: 0,
            y: 1,
            vertices: vec![[1.0, 2.0], [3.0, 4.0]],
        };
        assert!(two.shape().is_err());
        let bad = GateSpec::Ellipse {
            x: 0,
            y: 1,
            foci: [[f64::NAN, 0.0], [1.0, 1.0]],
            distance: 5.0,
        };
        assert!(bad.shape().is_err());
        let quadrant = GateSpec::Quadrant {
            x: 0,
            y: 1,
            split: [1.0, 1.0],
        };
        assert!(quadrant.shape().is_err());
        assert_eq!(quadrant.parameters(), (0, Some(1)));
    }

    #[test]
    fn statistics_are_named() {
        let spec: StatSpec =
            serde_json::from_value(serde_json::json!({"population": 4, "stat": "median", "parameter": 2}))
                .unwrap();
        assert_eq!(
            spec.request().unwrap(),
            StatRequest::of(PopulationId(4), Statistic::Median(2))
        );
        let count: StatSpec = serde_json::from_value(serde_json::json!({"stat": "count"})).unwrap();
        assert_eq!(count.request().unwrap(), StatRequest::of_sample(Statistic::Count));
        for bad in [
            serde_json::json!({"stat": "median"}),
            serde_json::json!({"stat": "percentile", "parameter": 0, "percentile": 140.0}),
            serde_json::json!({"stat": "kurtosis", "parameter": 0}),
        ] {
            let spec: StatSpec = serde_json::from_value(bad).unwrap();
            assert_eq!(spec.request().unwrap_err().code, "invalid");
        }
    }
}
