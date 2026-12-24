//! The math behind the kinetics window's numbers (`math.kinetics`): the
//! statistics of a time range, a point of the curve and the threshold.
//!
//! The command takes the arguments of `platforms.kinetics` and the number,
//! draws the curve again as that command does, and puts the working
//! (`flowgo_platforms::kinetics::Curve`) into words.

use flowgo_gate::PopulationId;
use flowgo_platforms::kinetics::{How, RangePoint, RangeWork, TimeRange, ValueWork};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::AppError;
use crate::kinetics::{KineticsArgs, KineticsSmoothing, KineticsStatistic, TimeCurve};
use crate::math::{Math, MathTable, Open, arg, called, input, names, num, opens, place, row, step, total};
use crate::math_fit::{events_input, same};
use crate::session::Session;

/// The arguments of `math.kinetics`: one number of a kinetics curve.
#[derive(Debug, Deserialize)]
pub struct KineticsMathArgs {
    /// The analysis, as `platforms.kinetics` takes it.
    #[serde(flatten)]
    pub analysis: KineticsArgs,
    /// Which number.
    pub number: KineticsNumber,
    /// For a number of a time range, its place in `ranges`, from 0.
    #[serde(default)]
    pub range: usize,
    /// For a point of the curve, its time bin, from 0.
    #[serde(default)]
    pub bin: usize,
}

/// A number of a kinetics curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KineticsNumber {
    /// The time of a range's highest point.
    PeakT,
    /// A range's highest point.
    Peak,
    /// The mean of a range's points.
    MeanY,
    /// The slope of the line through a range's points.
    Slope,
    /// The area under the curve in a range.
    Auc,
    /// How long a range is.
    Dt,
    /// The curve in one time bin, as shown.
    Point,
    /// The statistic of one time bin, before smoothing.
    Unsmoothed,
    /// The threshold.
    Threshold,
}

use KineticsNumber as N;

const NOT_COMPARED: &str = "FlowGo's kinetics numbers have not been compared with FlowJo's. Where FlowJo's documentation does not say how a number is worked out, this is FlowGo's choice.";

struct Writer<'a> {
    arguments: &'a KineticsArgs,
    drawn: &'a TimeCurve,
    math: Math,
}

impl Writer<'_> {
    fn open(&self, number: N, range: usize, bin: usize) -> Open {
        same(
            "math.kinetics",
            self.arguments,
            json!({ "number": number, "range": range, "bin": bin }),
        )
    }

    fn smoothed(&self) -> bool {
        self.arguments.smoothing != KineticsSmoothing::None
    }

    /// What time is counted in.
    fn unit(&self) -> &'static str {
        if self.drawn.time.is_some() { "s" } else { "events" }
    }

    fn finish(&mut self, what: &str, text: String, value: f64) {
        self.math.steps.push(step(what, text, value));
        self.math.result = Some(num(value));
    }

    /// Where the times come from.
    fn about_time(&mut self) {
        self.math.notes.push(match self.drawn.time {
            Some((position, _)) => format!(
                "Time is {} as stored × $TIMESTEP, in seconds. A bin's time is its middle.",
                self.drawn
                    .sample
                    .names
                    .get(position)
                    .map_or("the time parameter", String::as_str)
            ),
            None => "The sample has no time parameter, so the event number, from 0, stands in for time. A bin's time is its middle.".to_owned(),
        });
    }

    /// The points of the curve in a range, with up to two more columns that
    /// are added up after the values.
    fn points(
        &self,
        work: &RangeWork,
        about: &str,
        more: &[&str],
        cells: impl Fn(&RangePoint) -> Vec<f64>,
        sums: &[f64],
    ) -> MathTable {
        let time = format!("Time t, {}", self.unit());
        let mut columns = names(&["Bin", &time, "Y"]);
        columns.extend(names(more));
        MathTable {
            title: "The points of the curve in the range".into(),
            about: format!(
                "The time bins whose middle lies in the range. {about}A bin opens to how its Y was worked out."
            ),
            rows: work
                .points
                .iter()
                .map(|point| {
                    let mut line = vec![(point.bin + 1).to_string(), num(point.t), num(point.y)];
                    line.extend(cells(point).into_iter().map(num));
                    row(line, Some(self.open(N::Point, 0, point.bin)))
                })
                .collect(),
            totals: if sums.is_empty() {
                Vec::new()
            } else {
                vec![total("Added up", columns.len(), sums)]
            },
            columns,
        }
    }

    fn of_range(&mut self, number: N, at: usize, work: &RangeWork) {
        let stats = work.stats;
        let count = work.points.len();
        let mean_y = opens("Mean Y", stats.mean_y, Some(self.open(N::MeanY, at, 0)));
        match number {
            N::Peak => {
                self.math.formula = "The highest point of the curve in the range".into();
                let table = self.points(work, "", &[], |_| Vec::new(), &[]);
                self.math.tables.push(table);
                self.finish("", format!("the largest of the {count} values of Y"), stats.peak);
            }
            N::PeakT => {
                self.math.formula = "The time of the highest point of the curve in the range".into();
                let peak = self.open(N::Peak, at, 0);
                self.math.inputs.push(opens("Peak", stats.peak, Some(peak)));
                let table = self.points(work, "", &[], |_| Vec::new(), &[]);
                self.math.tables.push(table);
                self.finish(
                    "",
                    "the time of the first point as high as the peak".into(),
                    stats.peak_t,
                );
            }
            N::MeanY => {
                self.math.formula = "Sum of the points' Y ÷ points".into();
                let table = self.points(work, "", &[], |_| Vec::new(), &[work.sum_y]);
                self.math.tables.push(table);
                self.finish("", format!("{} ÷ {count}", num(work.sum_y)), stats.mean_y);
                self.math
                    .notes
                    .push("Each point counts the same, however many events its bin has.".into());
            }
            N::Slope => {
                self.math.formula = "Slope of the least squares line through the points: sum of (t − mean t) × (Y − mean Y) ÷ sum of (t − mean t)²".into();
                self.math.inputs.push(mean_y);
                let table = self.points(
                    work,
                    "",
                    &["(t − mean t) × (Y − mean Y)", "(t − mean t)²"],
                    |p| {
                        let t = p.t - work.mean_t;
                        vec![t * (p.y - stats.mean_y), t.powi(2)]
                    },
                    &[work.sxy, work.sxx],
                );
                self.math.tables.push(table);
                self.math.steps.push(step(
                    "Mean t",
                    format!("{} ÷ {count}", num(work.sum_t)),
                    work.mean_t,
                ));
                if work.sxx > 0.0 {
                    let text = format!("{} ÷ {}", num(work.sxy), num(work.sxx));
                    self.finish("", text, stats.slope);
                } else {
                    self.finish(
                        "One point has no slope, so it counts as 0",
                        "0".into(),
                        stats.slope,
                    );
                }
            }
            N::Auc => {
                self.math.formula =
                    "Sum of the areas between neighbouring points: time between them × mean of their Y"
                        .into();
                let table = self.points(
                    work,
                    "Area is the time since the point before × (Y before + Y) ÷ 2, and 0 for the first point. ",
                    &["Area"],
                    |p| vec![p.area],
                    &[stats.auc],
                );
                self.math.tables.push(table);
                self.finish("Added up", "the sum under the column Area".into(), stats.auc);
                self.math.notes.push("The area runs from the middle of the first bin to that of the last, and straight over a bin with no value.".into());
            }
            _ => {
                self.math.formula = "End t − Start t".into();
                self.math.inputs = vec![
                    input(format!("Start t, {}", self.unit()), num(stats.start_t)),
                    input(format!("End t, {}", self.unit()), num(stats.end_t)),
                ];
                self.finish(
                    "",
                    format!("{} − {}", num(stats.end_t), arg(stats.start_t)),
                    stats.dt,
                );
                self.math
                    .notes
                    .push("Start t and End t are where the range was marked.".into());
                return;
            }
        }
        self.about_time();
    }

    /// The working of a statistic of some events.
    fn value(&mut self, work: &ValueWork) {
        let count = work.events;
        match work.how {
            How::Ranked {
                percentile,
                place,
                low,
                high,
            } => {
                self.math.formula = "The value at place percentile ÷ 100 × (events − 1), with the values from low to high and the lowest at place 0. Between two places it is that far between their values".into();
                self.math.inputs.push(input("Percentile", num(percentile)));
                self.math
                    .inputs
                    .push(input(format!("Value at place {}", place.floor()), num(low)));
                if place.fract() > 0.0 {
                    self.math
                        .inputs
                        .push(input(format!("Value at place {}", place.ceil()), num(high)));
                }
                self.math.steps.push(step(
                    "Place",
                    format!("{} ÷ 100 × ({count} − 1)", num(percentile)),
                    place,
                ));
                if place.fract() > 0.0 {
                    let text = format!(
                        "{} + ({} − {}) × ({} − {})",
                        num(low),
                        num(high),
                        arg(low),
                        num(place),
                        place.floor()
                    );
                    self.finish("", text, work.value);
                } else {
                    self.finish("", format!("the value at place {}", num(place)), work.value);
                }
            }
            How::Mean { sum } => {
                self.math.formula = "Sum of the values ÷ events".into();
                self.math.inputs.push(input("Sum of the values", num(sum)));
                self.finish("", format!("{} ÷ {count}", num(sum)), work.value);
            }
            How::GeometricMean { log_sum, positive } => {
                self.math.formula =
                    "e to the power of the mean of the natural logarithms of the values above 0".into();
                self.math
                    .inputs
                    .push(input("Events with a value above 0", positive.to_string()));
                self.math.inputs.push(input("Sum of ln(value)", num(log_sum)));
                let mean = log_sum / positive as f64;
                self.math.steps.push(step(
                    "Mean of ln(value)",
                    format!("{} ÷ {positive}", num(log_sum)),
                    mean,
                ));
                self.finish("", format!("exp({})", num(mean)), work.value);
            }
            How::PercentOver { over } => {
                self.math.formula = "100 × events over the threshold ÷ events".into();
                self.math
                    .inputs
                    .push(input("Events over the threshold", over.to_string()));
                self.finish("", format!("100 × {over} ÷ {count}"), work.value);
            }
        }
    }

    /// The statistic of one bin's events.
    fn of_bin(&mut self, bin: usize) {
        let curve = &self.drawn.curve;
        let (span, width) = (curve.span(), curve.bin_width());
        let counted = curve.counts()[bin];
        for (name, bins) in [("from", bin), ("to", bin + 1)] {
            self.math.inputs.push(input(
                format!("The bin's time {name}, {}", self.unit()),
                num(span.start + bins as f64 * width),
            ));
        }
        self.math
            .inputs
            .push(input("Events in the bin", counted.to_string()));
        if let Some(threshold) = curve.threshold() {
            let open = self.open(N::Threshold, 0, 0);
            self.math.inputs.push(opens("Threshold", threshold, Some(open)));
        }
        self.about_time();
        let Some(work) = curve.bin_work(bin) else {
            self.math
                .notes
                .push("The bin has no events to take the statistic of, so the curve has a gap here.".into());
            return;
        };
        if self.arguments.over_threshold_only && !matches!(work.how, How::PercentOver { .. }) {
            self.math.inputs.push(input(
                "Events over the threshold, which are the ones used",
                work.events.to_string(),
            ));
        }
        self.value(&work);
    }

    /// One bin of a smoothed curve.
    fn of_smoothed(&mut self, bin: usize) {
        let curve = &self.drawn.curve;
        self.math.formula =
            "Sum of weight × value ÷ sum of the weights, over the bin and its neighbours".into();
        let Some(work) = curve.smooth_work(bin) else {
            self.math
                .notes
                .push("The bin has no value of its own, so it is not smoothed.".into());
            return;
        };
        let half = self.arguments.half_width.unwrap_or(2).max(1);
        let about = match self.arguments.smoothing {
            KineticsSmoothing::Gaussian => format!(
                "The bins up to {half} away. The weight is exp(−0.5 × (bins away ÷ {})²).",
                num(half as f64 / 2.0)
            ),
            _ => format!("The bins up to {half} away, which all weigh the same."),
        };
        let time = format!("Time, {}", self.unit());
        self.math.tables.push(MathTable {
            title: "The bin and its neighbours".into(),
            about: format!("{about} A bin with no value is left out. A bin opens to its value."),
            columns: names(&["Bin", &time, "Value", "Weight", "Weight × value"]),
            rows: work
                .parts
                .iter()
                .map(|&(at, weight, value)| {
                    row(
                        vec![
                            (at + 1).to_string(),
                            num(curve.center(at)),
                            num(value),
                            num(weight),
                            num(weight * value),
                        ],
                        Some(self.open(N::Unsmoothed, 0, at)),
                    )
                })
                .collect(),
            totals: vec![total("Added up", 5, &[work.weight, work.sum])],
        });
        self.finish(
            "",
            format!("{} ÷ {}", num(work.sum), num(work.weight)),
            work.value,
        );
        self.about_time();
    }

    fn threshold(&mut self) -> Result<(), AppError> {
        let curve = &self.drawn.curve;
        let value = curve
            .threshold()
            .ok_or_else(|| AppError::invalid("The curve uses no threshold."))?;
        let Some(work) = curve.threshold_work() else {
            self.math.formula = "The value given in the settings".into();
            self.finish("Fixed in the settings", "not calculated".into(), value);
            return Ok(());
        };
        if let Some((a, b)) = self.arguments.threshold_range {
            let range = TimeRange::new(a, b);
            for (name, t) in [("from", range.start), ("to", range.end)] {
                self.math.inputs.push(input(
                    format!("The baseline's time {name}, {}", self.unit()),
                    num(t),
                ));
            }
        }
        self.math
            .inputs
            .push(input("Events in the baseline", work.events.to_string()));
        self.about_time();
        self.value(&work);
        Ok(())
    }
}

impl Session {
    /// The math behind one number of a kinetics curve.
    pub fn kinetics_math(&self, arguments: &KineticsMathArgs) -> Result<Math, AppError> {
        let analysis = &arguments.analysis;
        let drawn = self.time_curve(analysis)?;
        let (number, at, bin) = (arguments.number, arguments.range, arguments.bin);
        let statistic = match analysis.statistic {
            KineticsStatistic::Median => "Median".to_owned(),
            KineticsStatistic::Mean => "Mean".into(),
            KineticsStatistic::GeometricMean => "Geometric mean".into(),
            KineticsStatistic::Percentile => {
                format!("Percentile {}", num(analysis.percentile.unwrap_or(50.0)))
            }
            KineticsStatistic::PercentOverThreshold => "Percent over the threshold".into(),
        };
        let mut writer = Writer {
            arguments: analysis,
            drawn: &drawn,
            math: Math::default(),
        };
        let what = match number {
            N::PeakT => "Time of the peak".into(),
            N::Peak => "Peak".into(),
            N::MeanY => "Mean Y".into(),
            N::Slope => "Slope".into(),
            N::Auc => "Area under the curve".into(),
            N::Dt => "Length of the range".into(),
            N::Threshold => "Threshold".into(),
            N::Point if writer.smoothed() => format!("Smoothed curve in bin {}", bin + 1),
            N::Point | N::Unsmoothed => format!("{statistic} in bin {}", bin + 1),
        };
        writer.math.title = format!("{what}, {}", called(&drawn.sample, analysis.parameter));
        let mut at_place = place(&drawn.sample, analysis.population.map(PopulationId));
        match number {
            N::Threshold => writer.threshold()?,
            N::Point | N::Unsmoothed => {
                if bin >= drawn.curve.bins() {
                    return Err(AppError::invalid(format!(
                        "The curve has no time bin {}.",
                        bin + 1
                    )));
                }
                if number == N::Point && writer.smoothed() {
                    writer.of_smoothed(bin);
                } else {
                    writer.of_bin(bin);
                }
            }
            _ => {
                let &(start, end) = analysis
                    .ranges
                    .get(at)
                    .ok_or_else(|| AppError::invalid(format!("There is no time range {}.", at + 1)))?;
                let work = drawn
                    .curve
                    .range_work(TimeRange::new(start, end))
                    .ok_or_else(|| AppError::invalid("No point of the curve lies in this time range."))?;
                at_place = format!("{at_place} · range {} · {statistic}", at + 1);
                writer.of_range(number, at, &work);
            }
        }
        if matches!(number, N::Threshold | N::Point | N::Unsmoothed) {
            let events = events_input(analysis.sample, analysis.population, drawn.events);
            writer.math.inputs.insert(0, events);
        }
        writer.math.place = at_place;
        writer.math.notes.push(NOT_COMPARED.into());
        Ok(writer.math)
    }
}
