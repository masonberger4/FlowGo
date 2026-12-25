//! The math behind a derived number: its formula, the values that went in
//! and each step to the result.
//!
//! Every `math.*` command answers one [`Math`], whatever the number is, so
//! the interface has one window for all of them. The engine that computes a
//! number also gives its working (`Evaluation::work` for statistics,
//! `formula::explain` for formula columns), from the same code that gives
//! the number itself. This module only puts the working into words. A new
//! kind of derived number needs its working from its own engine, a function
//! here that writes it as a [`Math`], and a command.
//!
//! Numbers are written in full, so that redoing a step on a calculator
//! gives the next number. An input that is itself derived names the command
//! that shows its math ([`Open`]).

use flowgo_gate::{ChannelMean, Moments, PopulationId, Ranked, StatWork, Statistic, Work};
use flowgo_table::formula::{self, FormulaWork};
use flowgo_table::{NumberStyle, SummaryWork, Value, explain_summary, written};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::analysis::Sampled;
use crate::error::AppError;
use crate::gating::StatSpec;
use crate::off_scale_results::OffScaleShare;
use crate::session::Session;
use crate::tables::{ColumnSpec, RunTable, TableRecord};

/// The math behind one number.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Math {
    /// What the number is, such as "Median of FITC-A".
    pub title: String,
    /// Where it was taken: the population and the sample, or the table.
    pub place: String,
    /// The formula, in words and signs.
    pub formula: String,
    /// The values that went in.
    pub inputs: Vec<MathInput>,
    /// Values that read better side by side than one at a time, such as
    /// those of every detector.
    pub tables: Vec<MathTable>,
    /// The steps, in order. The last one gives the result.
    pub steps: Vec<MathStep>,
    /// The result in full, or nothing when it has no value.
    pub result: Option<String>,
    /// What else a reader needs: what was left out, how it relates to
    /// FlowJo, why there is no value.
    pub notes: Vec<String>,
    /// The event the number is of, when it is one event's.
    pub event: Option<MathEvent>,
}

/// Rows of values behind a number.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MathTable {
    /// What it shows.
    pub title: String,
    /// How to read it.
    pub about: String,
    /// The column names. The first column names the rows.
    pub columns: Vec<String>,
    /// The rows.
    pub rows: Vec<MathRow>,
    /// Rows at the end that sum up the others.
    pub totals: Vec<Vec<String>>,
}

/// One row of a [`MathTable`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MathRow {
    /// The cells, one per column.
    pub cells: Vec<String>,
    /// How to see the math of what the row names, when it is derived too.
    pub open: Option<Open>,
}

/// The event a number is of, and the way to others. Asking the same
/// command again with another `event` gives that event's math.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MathEvent {
    /// The event, counted from 1 in the order of the file.
    pub number: u64,
    /// Events in the file.
    pub of: u64,
    /// The event of the population before it.
    pub previous: Option<u64>,
    /// The event of the population after it.
    pub next: Option<u64>,
}

/// One value that went into a number.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MathInput {
    /// What it is.
    pub name: String,
    /// The value in full, or nothing for an empty one.
    pub value: Option<String>,
    /// How to see its own math, when it is a derived number too.
    pub open: Option<Open>,
}

/// One step of the math.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MathStep {
    /// What the step does. Empty where the calculation says it all.
    pub what: String,
    /// The calculation with its numbers filled in.
    pub math: String,
    /// What it gives, or nothing for an empty result.
    pub result: Option<String>,
}

/// The command that shows the math of an input.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Open {
    /// A `math.*` command.
    pub command: &'static str,
    /// Its arguments.
    pub args: serde_json::Value,
}

/// The arguments of `math.stat`.
#[derive(Debug, Deserialize)]
pub struct StatMathArgs {
    /// The sample.
    pub sample: u64,
    /// The statistic, as `stats.compute` takes it.
    #[serde(flatten)]
    pub request: StatSpec,
    /// The plot the sample lies behind as a control. The events are then
    /// counted in the gates of the sample in front, on the plot's scales,
    /// and the statistic's population is one of that sample's.
    #[serde(default)]
    pub front: Option<Front>,
}

/// A plot with a control behind it, as `plot.frame` was asked for it.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Front {
    /// The sample in front.
    pub sample: u64,
    /// The position of its parameter on the horizontal axis.
    pub x: usize,
    /// The position of its parameter on the vertical axis. Nothing for a
    /// histogram.
    #[serde(default)]
    pub y: Option<usize>,
}

/// The arguments of `math.table`: one cell of a table's preview.
#[derive(Debug, Deserialize)]
pub struct TableMathArgs {
    /// The table.
    pub id: u64,
    /// The group whose samples are the rows, as for the preview.
    #[serde(default)]
    pub group: Option<u64>,
    /// The column, counted from 0 over all the table's columns, hidden ones
    /// included.
    pub column: usize,
    /// The sample whose row the cell is in.
    #[serde(default)]
    pub sample: Option<u64>,
    /// `mean` or `sd`, for a cell of the row at the end.
    #[serde(default)]
    pub summary: Option<String>,
}

/// The arguments of `math.event`: one event's value of a compensated,
/// unmixed or derived parameter.
#[derive(Debug, Deserialize)]
pub struct EventMathArgs {
    /// The sample.
    pub sample: u64,
    /// The population to pick the event from, or nothing for all events.
    #[serde(default)]
    pub population: Option<u64>,
    /// The parameter's position.
    pub parameter: usize,
    /// The event, counted from 1 in the order of the file. Without one it
    /// is the event in the middle: the one at the population's median.
    #[serde(default)]
    pub event: Option<u64>,
}

/// A number in full: the shortest digits that read back as the same number.
pub(crate) fn num(value: f64) -> String {
    let size = value.abs();
    if value != 0.0 && !(1e-6..1e16).contains(&size) {
        format!("{value:e}")
    } else {
        format!("{value}")
    }
}

/// A number inside a calculation, in brackets when it is negative.
pub(crate) fn arg(value: f64) -> String {
    if value < 0.0 {
        format!("({})", num(value))
    } else {
        num(value)
    }
}

pub(crate) fn input(name: impl Into<String>, value: String) -> MathInput {
    MathInput {
        name: name.into(),
        value: Some(value),
        open: None,
    }
}

pub(crate) fn step(what: impl Into<String>, math: String, result: f64) -> MathStep {
    MathStep {
        what: what.into(),
        math,
        result: Some(num(result)),
    }
}

/// An input that is derived too.
pub(crate) fn opens(name: impl Into<String>, value: f64, open: Option<Open>) -> MathInput {
    MathInput {
        open,
        ..input(name, num(value))
    }
}

/// A row of a table.
pub(crate) fn row(cells: Vec<String>, open: Option<Open>) -> MathRow {
    MathRow { cells, open }
}

/// A row at the end of a table: its name, then sums under the last columns.
pub(crate) fn total(name: &str, columns: usize, sums: &[f64]) -> Vec<String> {
    let mut cells = vec![String::new(); columns - sums.len()];
    cells[0] = name.to_owned();
    cells.extend(sums.iter().map(|sum| num(*sum)));
    cells
}

/// The names of a table's columns.
pub(crate) fn names(columns: &[&str]) -> Vec<String> {
    columns.iter().map(|name| (*name).to_owned()).collect()
}

/// A number added to or taken from another, written with its sign.
pub(crate) fn plus(value: f64) -> String {
    if value < 0.0 {
        format!("− {}", num(-value))
    } else {
        format!("+ {}", num(value))
    }
}

/// Said of the math of a run when the workspace has moved on.
pub(crate) const CHANGED_SINCE: &str = "The workspace has changed since this run. The math is of the numbers as they were; run the analysis again to bring them up to date.";

/// A table value in full.
fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Missing => None,
        Value::Number(number) => Some(num(*number)),
        Value::Text(text) => Some(text.clone()),
    }
}

/// What the statistic is called.
fn statistic_name(statistic: Statistic) -> String {
    match statistic {
        Statistic::Count => "Count".into(),
        Statistic::FreqOfParent => "Percent of parent".into(),
        Statistic::FreqOfGrandparent => "Percent of grandparent".into(),
        Statistic::FreqOfTotal => "Percent of total".into(),
        Statistic::FreqOf(_) => "Percent of".into(),
        Statistic::Mean(_) => "Mean".into(),
        Statistic::GeometricMean(_) => "Geometric mean".into(),
        Statistic::Median(_) => "Median".into(),
        Statistic::Percentile(_, percent) => format!("Percentile {}", num(percent)),
        Statistic::Mode(_) => "Mode".into(),
        Statistic::Sd(_) => "SD".into(),
        Statistic::Cv(_) => "CV".into(),
        Statistic::RobustSd(_) => "Robust SD".into(),
        Statistic::RobustCv(_) => "Robust CV".into(),
        Statistic::MedianAbsDev(_) => "Median absolute deviation".into(),
        _ => "Median absolute deviation, percent".into(),
    }
}

const NOT_COMPARED: &str = "This is the textbook definition, computed from every event. It has not been compared with FlowJo's. FlowJo's documentation says it takes most statistics from binned values, so its number can differ slightly.";
const NO_EVENTS: &str = "The population has no events to compute this from.";

/// What a parameter is called: its label with its name, or its name.
pub(crate) fn called(sample: &Sampled, position: usize) -> String {
    let name = &sample.names[position];
    match sample.described(position).0 {
        Some(label) if label != name => format!("{label} ({name})"),
        _ => name.clone(),
    }
}

/// The name of a population, or of all the events.
pub(crate) fn population_name(sample: &Sampled, id: Option<PopulationId>) -> String {
    id.and_then(|id| sample.def.as_ref()?.population(id))
        .map_or_else(|| "All events".to_owned(), |stored| stored.name.clone())
}

/// A population with those above it, and the sample.
pub(crate) fn place(sample: &Sampled, population: Option<PopulationId>) -> String {
    let mut path = Vec::new();
    let mut above = population;
    while let Some(id) = above {
        path.push(population_name(sample, Some(id)));
        above = sample.resolved.tree.get(id).and_then(|p| p.parent);
    }
    path.reverse();
    let path = if path.is_empty() {
        "All events".to_owned()
    } else {
        path.join(" / ")
    };
    format!("{path} · {}", sample.record.name)
}

/// Writes the working of one statistic of one sample.
struct Writer<'a> {
    sample: &'a Sampled,
    request: &'a StatSpec,
    /// The parameter's name, for a statistic of one.
    parameter: String,
    /// Events whose own math can be opened: a value and an event that has
    /// it. Only for a compensated, unmixed or derived parameter.
    examples: Vec<(f64, u64)>,
    /// The plot in front, when the sample is counted as its control.
    front: Option<&'a Front>,
    math: Math,
}

impl Writer<'_> {
    /// The name of a population, or of all the events.
    fn population(&self, id: Option<PopulationId>) -> String {
        population_name(self.sample, id)
    }

    /// Another statistic of this sample, to open from an input.
    fn other(&self, population: Option<u64>, stat: &str) -> Open {
        let of_parameter = !matches!(stat, "count");
        let mut args = json!({
            "sample": self.sample.id,
            "population": population,
            "stat": stat,
            "parameter": self.request.parameter.filter(|_| of_parameter),
        });
        if let Some(front) = self.front {
            args["front"] = json!(front);
        }
        Open {
            command: "math.stat",
            args,
        }
    }

    fn input(&mut self, name: impl Into<String>, value: String) {
        self.math.inputs.push(input(name, value));
    }

    /// An input that is another statistic of the same population.
    fn statistic(&mut self, name: &str, value: f64, stat: &str) {
        let open = Some(self.other(self.request.population, stat));
        self.math.inputs.push(MathInput {
            name: name.into(),
            value: Some(num(value)),
            open,
        });
    }

    /// How many events a statistic of a parameter was taken over.
    fn events(&mut self, name: &str, events: u64) {
        self.statistic(name, events as f64, "count");
    }

    /// The value of one event, which opens to its own math when it is
    /// calculated from the detectors.
    fn event_value(&mut self, name: String, value: f64) {
        let open = self
            .examples
            .iter()
            .find(|(of, _)| *of == value)
            .map(|(_, event)| Open {
                command: "math.event",
                args: json!({
                    "sample": self.sample.id,
                    "population": self.request.population,
                    "parameter": self.request.parameter,
                    "event": event,
                }),
            });
        self.math.inputs.push(MathInput {
            name,
            value: Some(num(value)),
            open,
        });
    }

    fn step(&mut self, what: impl Into<String>, math: String, result: f64) {
        self.math.steps.push(step(what, math, result));
    }

    fn write(&mut self, work: &StatWork, statistic: Statistic) {
        match &work.work {
            Work::Count { chain } => self.count(chain),
            Work::Frequency { whole } => self.frequency(work, *whole),
            Work::Moments(moments) => self.moments(work, moments, statistic),
            Work::ChannelMean(mean) => self.channel_mean(work, mean.as_ref()),
            Work::LogMean { positive, log_sum } => self.log_mean(work, *positive, *log_sum),
            Work::Percentile(at) => {
                self.math.formula = "The events in order of their value. The place is (events − 1) × percent ÷ 100, and the result lies between the two events around it: lower + fraction of the place × (upper − lower)".into();
                if let Some(at) = at {
                    self.events("Events", at.events);
                    self.ranked("event", at);
                }
                self.math.notes.push(NOT_COMPARED.into());
            }
            Work::Mode { bins, fullest } => {
                self.math.formula = format!(
                    "The scale of {} is divided into {bins} bins. The mode is the value at the middle of the bin with the most events",
                    self.parameter
                );
                if let (Some(fullest), Some(value)) = (fullest, work.value) {
                    self.events("Events", work.events - work.left_out);
                    self.input("Most events in one bin", fullest.events.to_string());
                    self.step(
                        "Middle of the fullest bin, on the scale",
                        format!("bin {} of {bins}", fullest.bin + 1),
                        value,
                    );
                }
                self.math.notes.push(NOT_COMPARED.into());
            }
            Work::Robust { low, high, median } => {
                self.robust(work, [low.as_ref(), high.as_ref(), median.as_ref()], statistic);
            }
            Work::Deviation { median, distance } => {
                self.deviation(work, median.as_ref(), distance.as_ref(), statistic);
            }
            _ => {}
        }
        if work.left_out > 0 {
            self.math.notes.push(format!(
                "{} of the population's events have no number for {} and are left out.",
                work.left_out, self.parameter
            ));
        }
        // A statistic over every event has no one event to open, so the
        // event in the middle stands for them.
        let over_all = matches!(
            work.work,
            Work::Moments(_) | Work::ChannelMean(_) | Work::LogMean { .. } | Work::Mode { .. }
        );
        if let (true, Some((value, _))) = (over_all, self.examples.first().copied()) {
            self.event_value("One of the events, the one in the middle".into(), value);
        }
        self.math.result = work.value.filter(|value| value.is_finite()).map(num);
    }

    fn count(&mut self, chain: &[(Option<PopulationId>, u64)]) {
        self.math.formula = "The events inside the gate, out of the events of its parent".into();
        let mut before: Option<(String, u64)> = None;
        for (id, count) in chain {
            let name = self.population(*id);
            match before {
                None => self.input(name.clone(), count.to_string()),
                Some((parent, of)) => self.step(
                    format!("Events of {parent} inside {name}"),
                    format!("{count} of {of}"),
                    *count as f64,
                ),
            }
            before = Some((name, *count));
        }
        if chain.len() == 1 {
            self.math.formula = "The events in the sample's file".into();
        }
    }

    fn frequency(&mut self, work: &StatWork, whole: Option<(Option<PopulationId>, u64)>) {
        let Some((id, whole)) = whole else {
            self.math.formula = "100 × events ÷ events of the population above".into();
            self.math
                .notes
                .push("There is no population above to compare with, so this has no value.".into());
            return;
        };
        let part = self.population(self.request.population.map(PopulationId));
        let of = self.population(id);
        self.math.formula = format!("100 × events in {part} ÷ events in {of}");
        self.events(&format!("Events in {part}"), work.events);
        let open = Some(self.other(id.map(|id| id.0), "count"));
        self.math.inputs.push(MathInput {
            name: format!("Events in {of}"),
            value: Some(whole.to_string()),
            open,
        });
        match work.value {
            Some(value) => self.step("Percentage", format!("100 × {} ÷ {whole}", work.events), value),
            None => self
                .math
                .notes
                .push(format!("{of} has no events, so this has no value.")),
        }
    }

    fn moments(&mut self, work: &StatWork, m: &Moments, statistic: Statistic) {
        let parameter = self.parameter.clone();
        self.math.formula = match statistic {
            Statistic::Mean(_) => format!("Sum of the events' {parameter} ÷ events"),
            Statistic::Sd(_) => "√( sum of (value − mean)² ÷ (events − 1) )".into(),
            _ => "100 × SD ÷ mean".into(),
        };
        self.math.notes.push(NOT_COMPARED.into());
        let sd = (m.events > 1).then(|| (m.squares / (m.events - 1) as f64).sqrt());
        match (statistic, sd) {
            _ if m.events == 0 => self.math.notes.push(NO_EVENTS.into()),
            (Statistic::Mean(_), _) => {
                self.events("Events", m.events);
                self.input(format!("Sum of their {parameter}"), num(m.sum));
                self.step("Mean", format!("{} ÷ {}", num(m.sum), m.events), m.mean);
                if m.sum / m.events as f64 != m.mean {
                    self.math.notes.push(
                        "FlowGo keeps the mean up to date event by event, so its last digits can differ from this division."
                            .into(),
                    );
                }
            }
            (_, None) => self
                .math
                .notes
                .push("One event has no spread, so this has no value.".into()),
            (Statistic::Sd(_), Some(sd)) => {
                self.events("Events", m.events);
                self.statistic("Mean", m.mean, "mean");
                self.input("Sum of (value − mean)²", num(m.squares));
                let variance = m.squares / (m.events - 1) as f64;
                self.step(
                    "Variance",
                    format!("{} ÷ ({} − 1)", num(m.squares), m.events),
                    variance,
                );
                self.step("Square root", format!("√{}", num(variance)), sd);
            }
            (_, Some(sd)) => {
                self.statistic("SD", sd, "sd");
                self.statistic("Mean", m.mean, "mean");
                match work.value {
                    Some(value) => self.step(
                        "Percentage",
                        format!("100 × {} ÷ {}", num(sd), arg(m.mean)),
                        value,
                    ),
                    None => self
                        .math
                        .notes
                        .push("The mean is zero, so this has no value.".into()),
                }
            }
        }
    }

    fn channel_mean(&mut self, work: &StatWork, mean: Option<&ChannelMean>) {
        self.math.formula = format!(
            "The scale of {} is divided into 4,096 channels. Average the events' whole channels, then read the value at that average off the scale",
            self.parameter
        );
        let Some(m) = mean else {
            self.math.notes.push(NO_EVENTS.into());
            return;
        };
        self.events("Events", m.events);
        self.input("Sum of their channels", m.channel_sum.to_string());
        self.input(format!("Value where channel {} begins", m.channel), num(m.low));
        self.input(
            format!("Value where channel {} begins", m.channel + 1),
            num(m.high),
        );
        self.step(
            "Mean channel, in single precision",
            format!("{} ÷ {}", m.channel_sum, m.events),
            m.mean_channel,
        );
        let between = m.low + (m.mean_channel - m.channel as f64) * (m.high - m.low);
        self.step(
            "Value at that channel, between the two around it",
            format!(
                "{} + ({} − {}) × ({} − {})",
                num(m.low),
                num(m.mean_channel),
                m.channel,
                num(m.high),
                arg(m.low)
            ),
            between,
        );
        self.step(
            "Rounded to single precision",
            format!("{} rounded", num(between)),
            m.single,
        );
        if let Some(value) = work.value.filter(|value| *value != m.single) {
            self.step(
                "As FlowJo stores a number of this size: 16 digits taken off one at a time in single precision",
                format!("{} stored", num(m.single)),
                value,
            );
        }
        self.math.notes.push("This is how FlowJo computes a geometric mean on a biexponential scale, checked against its own workspaces. It depends on the scale's settings.".into());
    }

    fn log_mean(&mut self, work: &StatWork, positive: u64, log_sum: f64) {
        self.math.formula = "exp( sum of ln(value) ÷ events above zero )".into();
        let below = work.events - work.left_out - positive;
        if below > 0 {
            self.math.notes.push(format!(
                "{below} events at or below zero have no logarithm and are left out."
            ));
        }
        self.math.notes.push(NOT_COMPARED.into());
        let Some(value) = work.value else {
            self.math
                .notes
                .push("No event is above zero, so this has no value.".into());
            return;
        };
        self.input("Events above zero", positive.to_string());
        self.input("Sum of ln(value)", num(log_sum));
        let mean = log_sum / positive as f64;
        self.step("Mean logarithm", format!("{} ÷ {positive}", num(log_sum)), mean);
        self.step("Back to a value", format!("exp({})", num(mean)), value);
    }

    /// The two inputs and the two steps of a percentile. `thing` is what is
    /// in order.
    ///
    /// A place that is a whole number is one of the values itself, and the
    /// next value plays no part.
    fn ranked(&mut self, thing: &str, at: &Ranked) {
        let below = at.rank.floor();
        let place = below as u64 + 1;
        self.event_value(format!("Value of {thing} {place} in order"), at.low);
        let whole = at.rank == below;
        if !whole {
            self.event_value(format!("Value of {thing} {} in order", place + 1), at.high);
        }
        self.step(
            "Place in the order, the first being 0",
            format!("({} − 1) × {} ÷ 100", at.events, num(at.percent)),
            at.rank,
        );
        let math = if whole {
            format!("the value of {thing} {place}")
        } else {
            format!(
                "{} + ({} − {}) × ({} − {})",
                num(at.low),
                num(at.rank),
                num(below),
                num(at.high),
                arg(at.low)
            )
        };
        self.step("Value at that place", math, at.value);
    }

    fn robust(&mut self, work: &StatWork, parts: [Option<&Ranked>; 3], statistic: Statistic) {
        let is_sd = matches!(statistic, Statistic::RobustSd(_));
        self.math.formula = if is_sd {
            "(84.13th percentile − 15.87th percentile) ÷ 2".into()
        } else {
            "100 × robust SD ÷ median".into()
        };
        self.math.notes.push(NOT_COMPARED.into());
        let [Some(low), Some(high), Some(median)] = parts else {
            self.math.notes.push(NO_EVENTS.into());
            return;
        };
        let sd = (high.value - low.value) / 2.0;
        if is_sd {
            self.events("Events", low.events);
            for (name, at) in [("84.13th percentile", high), ("15.87th percentile", low)] {
                let mut open = self.other(self.request.population, "percentile");
                open.args["percentile"] = json!(at.percent);
                self.math.inputs.push(MathInput {
                    name: name.into(),
                    value: Some(num(at.value)),
                    open: Some(open),
                });
            }
            self.step(
                "Half the distance",
                format!("({} − {}) ÷ 2", num(high.value), arg(low.value)),
                sd,
            );
            return;
        }
        self.statistic("Robust SD", sd, "robust_sd");
        self.statistic("Median", median.value, "median");
        self.percentage_of_median(work, sd, median);
    }

    fn percentage_of_median(&mut self, work: &StatWork, part: f64, median: &Ranked) {
        match work.value {
            Some(value) => self.step(
                "Percentage",
                format!("100 × {} ÷ {}", num(part), arg(median.value)),
                value,
            ),
            None => self
                .math
                .notes
                .push("The median is zero, so this has no value.".into()),
        }
    }

    fn deviation(
        &mut self,
        work: &StatWork,
        median: Option<&Ranked>,
        distance: Option<&Ranked>,
        statistic: Statistic,
    ) {
        let plain = matches!(statistic, Statistic::MedianAbsDev(_));
        self.math.formula = if plain {
            "The median of the events' distances from the median, |value − median|".into()
        } else {
            "100 × median absolute deviation ÷ median".into()
        };
        self.math.notes.push(NOT_COMPARED.into());
        let (Some(median), Some(distance)) = (median, distance) else {
            self.math.notes.push(NO_EVENTS.into());
            return;
        };
        if plain {
            self.events("Events", distance.events);
            self.statistic("Median", median.value, "median");
            self.ranked("distance", distance);
        } else {
            self.statistic("Median absolute deviation", distance.value, "mad");
            self.statistic("Median", median.value, "median");
            self.percentage_of_median(work, distance.value, median);
        }
    }
}

impl Session {
    /// The math behind one statistic of a sample.
    pub fn statistic_math(&self, arguments: &StatMathArgs) -> Result<Math, AppError> {
        let Some(front) = &arguments.front else {
            let sample = self.sampled(arguments.sample)?;
            return self.math_of(&sample, &arguments.request, None, true);
        };
        let ahead = self.sampled(front.sample)?;
        let (behind, _, _) = self.behind(&ahead, arguments.sample, front.x, front.y)?;
        let mut math = self.math_of(&behind, &arguments.request, Some(front), false)?;
        math.notes.push(format!(
            "{} is counted in the gates of {}, as drawn on the plot. Its own gates may differ.",
            behind.record.name, ahead.record.name
        ));
        Ok(math)
    }

    /// The math behind one statistic of `sample`. With `examples`, a value
    /// calculated from the detectors opens to the math of an event that has
    /// it, which takes a search for the event.
    pub(crate) fn math_of(
        &self,
        sample: &Sampled,
        spec: &StatSpec,
        front: Option<&Front>,
        examples: bool,
    ) -> Result<Math, AppError> {
        let (request, work) = self.statistic_work(sample, spec)?;
        let parameter = spec.parameter.map(|position| called(sample, position));
        let mut writer = Writer {
            sample,
            request: spec,
            parameter: parameter.clone().unwrap_or_default(),
            examples: if examples {
                self.example_events(sample, spec, &work)?
            } else {
                Vec::new()
            },
            front,
            math: Math::default(),
        };
        let name = statistic_name(request.statistic);
        writer.math.title = match (&parameter, request.statistic) {
            (Some(parameter), _) => format!("{name} of {parameter}"),
            (None, Statistic::FreqOf(id)) => format!("{name} {}", writer.population(Some(id))),
            (None, _) => name,
        };
        writer.math.place = place(sample, request.population);
        writer.write(&work, request.statistic);
        let mut math = writer.math;
        let share = self.off_scale_shares(sample, &[request])?.pop().flatten();
        math.notes.extend(
            share
                .filter(OffScaleShare::worth_saying)
                .map(|share| share.sentence()),
        );
        Ok(math)
    }

    /// The math behind one cell of a table's preview.
    pub fn table_math(&self, arguments: &TableMathArgs) -> Result<Math, AppError> {
        let run = RunTable {
            id: arguments.id,
            group: arguments.group,
            samples: None,
            path: None,
            summary_rows: None,
            layout: None,
            math: false,
        };
        let (table, samples) = self.preview_rows(&run)?;
        let column = table
            .columns
            .get(arguments.column)
            .ok_or_else(|| AppError::not_found("The table has no such column."))?;
        let mut math = match (arguments.sample, arguments.summary.as_deref()) {
            (Some(sample), None) => {
                let row = samples
                    .iter()
                    .position(|id| *id == sample)
                    .ok_or_else(|| AppError::not_found("The table has no row for that sample."))?;
                match &column.value {
                    ColumnSpec::Keyword { .. } => {
                        return Err(AppError::invalid(
                            "That cell shows a keyword of the file, which is not calculated.",
                        ));
                    }
                    ColumnSpec::Statistic { .. } => self.statistic_cell(&table, arguments.column, sample)?,
                    ColumnSpec::Formula { formula } => {
                        self.formula_cell(&table, &samples, row, formula, arguments)?
                    }
                }
            }
            (None, Some(which @ ("mean" | "sd"))) => {
                self.summary_cell(&table, &samples, which == "mean", arguments)?
            }
            _ => {
                return Err(AppError::invalid(
                    "A cell is in the row of a sample, or in the row mean or sd.",
                ));
            }
        };
        if math.title.is_empty() {
            math.title = column.definition().label();
        }
        Ok(math)
    }

    fn statistic_cell(&self, table: &TableRecord, column: usize, sample: u64) -> Result<Math, AppError> {
        let column = &table.columns[column];
        let sampled = self.sampled(sample)?;
        let request = column
            .request(&sampled)
            .map_err(AppError::invalid)?
            .ok_or_else(|| AppError::invalid("That column holds no statistic."))?;
        let mut math = self.math_of(&sampled, &request, None, true)?;
        round_for_table(&mut math, column);
        Ok(math)
    }

    fn formula_cell(
        &self,
        table: &TableRecord,
        samples: &[u64],
        row: usize,
        text: &str,
        arguments: &TableMathArgs,
    ) -> Result<Math, AppError> {
        let definition = table.definition();
        // One row is enough unless a formula reads another.
        let (needed, at) = if formula::reads_other_rows(&definition) {
            (samples, row)
        } else {
            (&samples[row..=row], 0)
        };
        let (names, mut rows) = self.full_rows(table, needed);
        let work = formula::explain(&definition, &mut rows, at, arguments.column)
            .map_err(|problem| AppError::invalid(format!("The formula cannot be computed: {problem}.")))?;
        Ok(formula_math(table, &work, text, (needed, &names, at), arguments))
    }

    fn summary_cell(
        &self,
        table: &TableRecord,
        samples: &[u64],
        is_mean: bool,
        arguments: &TableMathArgs,
    ) -> Result<Math, AppError> {
        let column = &table.columns[arguments.column];
        // A formula may need the whole table; any other column only itself.
        let is_formula = matches!(column.value, ColumnSpec::Formula { .. });
        let (names, values): (Vec<String>, Vec<Value>) = if is_formula {
            let (names, mut rows) = self.full_rows(table, samples);
            formula::fill(&table.definition(), &mut rows);
            let values = rows.into_iter().map(|mut row| row.swap_remove(arguments.column));
            (names, values.collect())
        } else {
            let alone = TableRecord {
                columns: vec![column.clone()],
                ..table.clone()
            };
            let (names, rows) = self.full_rows(&alone, samples);
            (names, rows.into_iter().flatten().collect())
        };
        let rows = names.into_iter().zip(values).zip(samples.iter().copied());
        Ok(summary_math(table, rows, is_mean, arguments))
    }
}

/// The math of a formula's cell from its working. `rows` are the samples
/// and names of the rows the working was done over, and the cell's own row.
pub(crate) fn formula_math(
    table: &TableRecord,
    work: &FormulaWork,
    text: &str,
    (samples, names, at): (&[u64], &[String], usize),
    arguments: &TableMathArgs,
) -> Math {
    let mut math = Math {
        place: format!("{} · {}", table.name, names[at]),
        formula: text.to_owned(),
        result: value_text(&work.value),
        ..Math::default()
    };
    for read in &work.inputs {
        let column = &table.columns[read.column];
        let label = column.definition().label();
        let sample = read.row.map(|row| samples[row]);
        math.inputs.push(MathInput {
            name: match read.row {
                Some(row) if row == at => label,
                Some(row) => format!("{label}, row {} ({})", row + 1, names[row]),
                None => format!("{label}, a row outside the table"),
            },
            value: value_text(&read.value),
            open: sample
                .filter(|_| !matches!(column.value, ColumnSpec::Keyword { .. }))
                .map(|sample| Open {
                    command: "math.table",
                    args: json!({
                        "id": arguments.id,
                        "group": arguments.group,
                        "sample": sample,
                        "column": read.column,
                    }),
                }),
        });
    }
    for step in &work.steps {
        math.steps.push(MathStep {
            what: String::new(),
            math: step.math.clone(),
            result: value_text(&step.result),
        });
    }
    if math.result.is_none() {
        math.notes.push(
            "An empty cell, a division by zero or text where a number is needed leaves the formula's cell empty."
                .into(),
        );
    }
    if !math.inputs.is_empty() {
        math.notes
            .push("A formula reads the values in full, not the rounded ones the table shows.".into());
    }
    round_for_table(&mut math, &table.columns[arguments.column]);
    math
}

/// The formula and the steps of a mean or an SD of numbers already listed as
/// inputs.
pub(crate) fn spread_steps(math: &mut Math, work: &SummaryWork, is_mean: bool) {
    math.formula = if is_mean {
        "Sum of the numbers ÷ how many there are".into()
    } else {
        "√( sum of (number − mean)² ÷ (numbers − 1) )".into()
    };
    let Some((mean, _)) = work.mean else { return };
    math.steps.push(step(
        "Sum of the numbers",
        format!("{} numbers", work.count),
        work.sum,
    ));
    math.steps
        .push(step("Mean", format!("{} ÷ {}", num(work.sum), work.count), mean));
    let (false, Some((sd, _))) = (is_mean, &work.sd) else {
        return;
    };
    let variance = work.squares / (work.count - 1) as f64;
    math.steps.push(step(
        "Sum of the squared distances from the mean",
        format!("(number − {})², added up", arg(mean)),
        work.squares,
    ));
    math.steps.push(step(
        "Variance",
        format!("{} ÷ ({} − 1)", num(work.squares), work.count),
        variance,
    ));
    math.steps
        .push(step("Square root", format!("√{}", num(variance)), *sd));
}

/// The math of a column's mean or SD, from the rows' names, values in full
/// and samples.
pub(crate) fn summary_math(
    table: &TableRecord,
    rows: impl Iterator<Item = ((String, Value), u64)>,
    is_mean: bool,
    arguments: &TableMathArgs,
) -> Math {
    let column = &table.columns[arguments.column];
    let definition = column.definition();
    let mut numbers = Vec::new();
    let mut math = Math {
        title: format!(
            "{} of {}",
            if is_mean { "Mean" } else { "SD" },
            definition.label()
        ),
        place: table.name.clone(),
        ..Math::default()
    };
    for ((name, value), sample) in rows {
        let Value::Number(value) = value else { continue };
        let (_, Some(number)) = written(value, &definition, NumberStyle::FlowJo) else {
            continue;
        };
        numbers.push(number);
        math.inputs.push(MathInput {
            name,
            value: Some(num(number)),
            open: Some(Open {
                command: "math.table",
                args: json!({
                    "id": arguments.id,
                    "group": arguments.group,
                    "sample": sample,
                    "column": arguments.column,
                }),
            }),
        });
    }
    let work = explain_summary(&numbers, &definition, NumberStyle::FlowJo);
    spread_steps(&mut math, &work, is_mean);
    let shown = if is_mean { work.mean } else { work.sd };
    match shown {
        Some((value, cell)) => {
            math.result = Some(num(value));
            rounded(&mut math, cell.text());
        }
        None if work.count == 0 => math.notes.push("The column has no numbers.".into()),
        None => math
            .notes
            .push("One number has no spread, so this has no value.".into()),
    }
    math.notes
        .push("Like FlowJo, this uses the numbers as the table shows them, after rounding.".into());
    math
}

/// Adds the rounding of a table's cell to the math of its value.
pub(crate) fn round_for_table(math: &mut Math, column: &crate::tables::ColumnRecord) {
    let Some(value) = math.result.as_ref().and_then(|text| text.parse::<f64>().ok()) else {
        return;
    };
    let (cell, _) = written(value, &column.definition(), NumberStyle::FlowJo);
    rounded(math, cell.text());
}

pub(crate) fn rounded(math: &mut Math, cell: &str) {
    let Some(full) = math.result.clone() else { return };
    if cell != full {
        math.steps.push(MathStep {
            what: "Rounded the way FlowJo writes a table".into(),
            math: format!("{full} rounded"),
            result: Some(cell.to_owned()),
        });
    }
}

/// Checks that every kind of math passes.
#[cfg(test)]
pub(crate) mod testing {
    use flowgo_analysis::Formula;

    use super::*;

    /// A calculation redone from its text alone, or nothing when it is in words.
    fn redone(text: &str) -> Option<f64> {
        let mut text = text.to_owned();
        for (sign, plain) in [
            ("×", "*"),
            ("÷", "/"),
            ("−", "-"),
            ("²", "^2"),
            ("log10(", "log("),
        ] {
            text = text.replace(sign, plain);
        }
        let formula = Formula::parse(&format!("{text} + 0 * [x]")).ok()?;
        Some(formula.bind(&["x".to_owned()]).unwrap().work(&[0.0]).value)
    }

    /// The steps can be redone, the last gives `value` or `rounded`, tables
    /// add up, and everything that `open` can open gives the number it stands
    /// behind. Counts the steps redone.
    pub(crate) fn check(
        math: &Math,
        value: Option<f64>,
        rounded: Option<f64>,
        open: &dyn Fn(&Open) -> Option<Math>,
    ) -> usize {
        let what = format!("{} of {}", math.title, math.place);
        assert_eq!(math.result, value.map(num), "{what}");
        let mut count = 0;
        for step in &math.steps {
            let result: f64 = step.result.as_ref().unwrap().parse().unwrap();
            if let Some(again) = redone(&step.math) {
                assert!(
                    (again - result).abs() <= 1e-9 * result.abs().max(1.0),
                    "{what}: {} gives {again}, not {result}",
                    step.math
                );
                count += 1;
            }
        }
        if value.is_some() {
            let last = math.steps.last().unwrap().result.as_ref();
            assert!(
                last == math.result.as_ref() || last == rounded.map(num).as_ref(),
                "{what}"
            );
        }
        for input in &math.inputs {
            if let Some(opened) = input.open.as_ref().and_then(open) {
                assert_eq!(opened.result, input.value, "{what}: {}", input.name);
            }
        }
        for table in &math.tables {
            for row in &table.rows {
                assert_eq!(row.cells.len(), table.columns.len(), "{what}");
                let opened = row.open.as_ref().and_then(open);
                if let Some(result) = opened.and_then(|math| math.result) {
                    assert!(row.cells.contains(&result), "{what}: {:?} {result}", row.cells);
                }
            }
            for total in &table.totals {
                assert_eq!(total.len(), table.columns.len(), "{what}");
                for (at, sum) in total
                    .iter()
                    .enumerate()
                    .skip(1)
                    .filter(|(_, sum)| !sum.is_empty())
                {
                    let sum: f64 = sum.parse().unwrap();
                    let cells = table.rows.iter().map(|row| row.cells[at].parse::<f64>().unwrap());
                    let again: f64 = cells.sum();
                    assert!(
                        (again - sum).abs() <= 1e-9 * sum.abs().max(1.0),
                        "{what}: {again} {sum}"
                    );
                }
            }
        }
        count
    }
}
