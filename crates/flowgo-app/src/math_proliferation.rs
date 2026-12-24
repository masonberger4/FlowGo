//! The math behind the proliferation window's numbers
//! (`math.proliferation`): the generations, FlowJo's indices, the peaks'
//! ratio and CV, the RMSD and the events on the scale.
//!
//! The command takes the arguments of `platforms.proliferation` and the
//! number, fits the model again as that command does, and puts the working
//! (`flowgo_platforms::proliferation::work`) into words.

use flowgo_gate::PopulationId;
use flowgo_platforms::proliferation::{Generation, ProliferationWork};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::AppError;
use crate::math::{Math, MathTable, Open, called, input, names, num, opens, place, row, step, total};
use crate::math_fit::{self, Number, SEARCH, bins, events_input, numbers, root_mean_square, same};
use crate::proliferation::{DyeFit, ProliferationArgs};
use crate::session::Session;

/// The arguments of `math.proliferation`: one number of a proliferation
/// model.
#[derive(Debug, Deserialize)]
pub struct ProliferationMathArgs {
    /// The analysis, as `platforms.proliferation` takes it.
    #[serde(flatten)]
    pub analysis: ProliferationArgs,
    /// Which number.
    pub number: ProliferationNumber,
    /// The generation, for a number of one. 0 is the undivided cells.
    #[serde(default)]
    pub generation: usize,
}

/// A number of a proliferation model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProliferationNumber {
    /// A generation's share of the events.
    Percent,
    /// A generation's events.
    Count,
    /// Where a generation's peak is.
    Mean,
    /// Average divisions of a starting cell.
    DivisionIndex,
    /// Average divisions of the cells that divided.
    ProliferationIndex,
    /// Percent of the starting cells that divided.
    PercentDivided,
    /// Fold expansion of the culture.
    ExpansionIndex,
    /// Fold expansion of the cells that divided.
    ReplicationIndex,
    /// The ratio of each peak to the one before.
    Ratio,
    /// The CV of every peak.
    Cv,
    /// The root mean square of observed minus modelled counts.
    Rmsd,
    /// Events on the histogram's scale.
    OnScale,
}

use ProliferationNumber as N;

const NOT_COMPARED: &str = "FlowGo's fit has not been compared with FlowJo's. The shape of the peaks, a CV in fluorescence rather than on the axis, and dividing by the count in the fit are FlowGo's choices.";
const DOCUMENTED: &str = "The formula is that of FlowJo's documentation, and gives the numbers of the example there. The events of each generation come from FlowGo's own fit, which has not been compared with FlowJo's.";
const FIXED: &str = "Fixed in the settings";

struct Writer<'a> {
    arguments: &'a ProliferationArgs,
    fit: &'a DyeFit,
    work: &'a ProliferationWork,
    math: Math,
}

impl Writer<'_> {
    fn open(&self, number: N, generation: usize) -> Option<Open> {
        Some(same(
            "math.proliferation",
            self.arguments,
            json!({ "number": number, "generation": generation }),
        ))
    }

    fn takes(&mut self, name: &str, value: f64, number: N, generation: usize) {
        let open = self.open(number, generation);
        self.math.inputs.push(opens(name, value, open));
    }

    fn finish(&mut self, what: &str, text: String, value: f64) {
        self.math.steps.push(step(what, text, value));
        self.math.result = Some(num(value));
    }

    /// Every generation, with the starting cells and divisions it stands for.
    fn generations(&self) -> MathTable {
        let sums = &self.work.divisions;
        MathTable {
            title: "The generations".into(),
            about: "A cell of generation i is one of 2^i that a starting cell became, so N events there stand for N ÷ 2^i starting cells, each of which divided i times. A generation opens to its events.".into(),
            columns: names(&[
                "Generation, i",
                "2^i",
                "Events, N",
                "Starting cells, N ÷ 2^i",
                "Divisions, i × N ÷ 2^i",
            ]),
            rows: self
                .work
                .result
                .generations
                .iter()
                .map(|g| {
                    let cells = 2_f64.powi(g.index as i32);
                    row(
                        vec![
                            g.index.to_string(),
                            num(cells),
                            num(g.count),
                            num(g.count / cells),
                            num(g.index as f64 * g.count / cells),
                        ],
                        self.open(N::Count, g.index),
                    )
                })
                .collect(),
            totals: vec![total("Added up", 5, &[sums.total, sums.start, sums.divisions])],
        }
    }

    /// One of FlowJo's statistics.
    fn index(&mut self, number: N) {
        let sums = self.work.divisions;
        let indices = self.work.result.indices;
        let undivided = self.work.result.generations[0].count;
        self.math.tables.push(self.generations());
        self.math.notes.push(DOCUMENTED.into());
        let (formula, value) = match number {
            N::DivisionIndex => ("All divisions ÷ all starting cells", Some(indices.division_index)),
            N::ProliferationIndex => (
                "All divisions ÷ the starting cells that divided",
                indices.proliferation_index,
            ),
            N::PercentDivided => (
                "100 × the starting cells that divided ÷ all starting cells",
                Some(indices.percent_divided),
            ),
            N::ExpansionIndex => ("All events ÷ all starting cells", Some(indices.expansion_index)),
            _ => (
                "Events of generation 1 and later ÷ the starting cells that divided",
                indices.replication_index,
            ),
        };
        self.math.formula = formula.into();
        let Some(value) = value else {
            self.math
                .notes
                .push("No cell divided in this model, so there is nothing to divide by.".into());
            return;
        };
        let started = "Starting cells that divided: all but those of generation 0";
        let less = |all: f64| format!("{} − {}", num(all), num(undivided));
        let text = match number {
            N::DivisionIndex => format!("{} ÷ {}", num(sums.divisions), num(sums.start)),
            N::ExpansionIndex => format!("{} ÷ {}", num(sums.total), num(sums.start)),
            _ => {
                self.math
                    .steps
                    .push(step(started, less(sums.start), sums.divided_start));
                match number {
                    N::ProliferationIndex => {
                        format!("{} ÷ {}", num(sums.divisions), num(sums.divided_start))
                    }
                    N::PercentDivided => {
                        format!("100 × {} ÷ {}", num(sums.divided_start), num(sums.start))
                    }
                    _ => {
                        self.math.steps.push(step(
                            "Events of generation 1 and later",
                            less(sums.total),
                            sums.divided,
                        ));
                        format!("{} ÷ {}", num(sums.divided), num(sums.divided_start))
                    }
                }
            }
        };
        self.finish("", text, value);
    }

    /// The numbers of the model and the bins they were fitted to.
    fn fitted(&mut self) {
        let (work, result) = (self.work, &self.work.result);
        let percent = |found: flowgo_platforms::Searched| flowgo_platforms::Searched {
            start: found.start * 100.0,
            value: found.value * 100.0,
            ..found
        };
        let mut rows = vec![
            Number::new(
                "Peak of generation 0",
                result.generations[0].mean,
                work.generation0,
                "fixed",
            ),
            Number::new("Peak ratio", result.ratio, work.ratio, "fixed"),
            Number::new(
                "CV of every peak, %",
                result.cv * 100.0,
                work.cv.map(percent),
                "fixed",
            ),
        ];
        rows.extend(work.peaks.iter().enumerate().map(|(g, peak)| Number {
            name: format!("Events of the peak of generation {g}"),
            start: "solved".into(),
            value: peak.events,
            moved: Some((Some(peak.lower), Some(peak.higher))),
        }));
        self.math.tables.push(numbers(rows));
        self.math.tables.push(self.bins(
            "(count − model)² ÷ count",
            " A bin with no events is divided by 1.",
            &work.terms,
            work.sum,
        ));
        self.math.notes.push("For each position, ratio and CV that is tried, the events of the peaks are solved for: the ones that make the sum smallest, none below 0.".into());
        self.math.notes.push(self.shape());
        if work.generation0.is_some() {
            self.math.notes.push("Generation 0 starts at the brightest peak of the histogram, averaged over five bins, that is at least a tenth as high as the highest.".into());
        }
    }

    /// What a peak looks like.
    fn shape(&self) -> String {
        format!(
            "A peak has in each bin its events × the share of a normal curve on the log10 axis that lies between the edges of the bin. The curve's SD follows from the CV: sqrt(ln(1 + CV²)) ÷ ln(10) = {} decades.",
            num(self.work.result.sd)
        )
    }

    fn bins(&self, last: &str, more: &str, values: &[f64], sum: f64) -> MathTable {
        let (hist, curves) = (&self.fit.hist, &self.work.result.curves);
        bins(
            "The bins of the histogram",
            format!(
                "From is the low edge of the bin, as log10 of the fluorescence. The model is the peaks of all generations added up.{more}"
            ),
            &["From, log10", "Count", "Model", last],
            0..hist.counts().len(),
            |i| {
                let model = curves.iter().map(|curve| curve[i]).sum::<f64>();
                vec![hist.edge(i), hist.counts()[i], model, values[i]]
            },
            sum,
        )
    }

    /// A number that only the fit gives, unless the settings fix it.
    fn searched(&mut self, value: f64, fixed: bool) {
        if fixed {
            self.math.formula = "The value typed in the settings".into();
            self.finish(FIXED, "not fitted".into(), value);
            return;
        }
        self.math.formula = "The numbers that bring the model closest to the histogram: the smallest sum of (count − model)² ÷ count".into();
        self.fitted();
        self.finish("Found by trying, not by a formula", SEARCH.into(), value);
    }

    fn count(&mut self, of: Generation) {
        let peak = self.work.peaks[of.index];
        self.math.formula = "Events of the generation's peak × the part of the peak on the histogram".into();
        self.math
            .inputs
            .push(input("Events of the whole peak", num(peak.events)));
        self.math
            .inputs
            .push(input("Part of it on the histogram", num(peak.inside)));
        self.takes("Where the peak is", of.mean, N::Mean, of.index);
        self.takes("CV of every peak, %", self.work.result.cv * 100.0, N::Cv, 0);
        self.fitted();
        self.finish(
            "",
            format!("{} × {}", num(peak.events), num(peak.inside)),
            of.count,
        );
        self.math
            .notes
            .push("These are events of the model, not counted cells, so they are not whole numbers.".into());
    }

    fn mean(&mut self, of: Generation) {
        if of.index == 0 {
            return self.searched(of.mean, self.work.generation0.is_none());
        }
        let first = self.work.result.generations[0].mean;
        let ratio = self.work.result.ratio;
        self.math.formula = "Peak of generation 0 × peak ratio ^ generation".into();
        self.takes("Peak of generation 0", first, N::Mean, 0);
        self.takes("Peak ratio", ratio, N::Ratio, 0);
        self.math.inputs.push(input("Generation", of.index.to_string()));
        self.finish(
            "",
            format!("{} × {} ^ {}", num(first), num(ratio), of.index),
            of.mean,
        );
    }

    fn write(&mut self, number: N, of: Generation) {
        let result = &self.work.result;
        match number {
            N::Percent => {
                let all = self.work.divisions.total;
                self.math.formula = "100 × events of the generation ÷ events of all generations".into();
                self.math.tables.push(MathTable {
                    title: "The generations".into(),
                    about: "The events of each generation in the model. A generation opens to its math."
                        .into(),
                    columns: names(&["Generation", "Events"]),
                    rows: result
                        .generations
                        .iter()
                        .map(|g| {
                            row(
                                vec![g.index.to_string(), num(g.count)],
                                self.open(N::Count, g.index),
                            )
                        })
                        .collect(),
                    totals: vec![total("Added up", 2, &[all])],
                });
                let text = format!("100 × {} ÷ {}", num(of.count), num(all));
                self.finish("", text, of.percent);
            }
            N::Count => self.count(of),
            N::Mean => self.mean(of),
            N::Ratio => self.searched(result.ratio, self.work.ratio.is_none()),
            N::Cv => self.searched(result.cv * 100.0, self.work.cv.is_none()),
            N::Rmsd => {
                self.math.formula = "Square root of the mean over the bins of (count − model)²".into();
                let hist = &self.fit.hist;
                let squares: Vec<f64> = (0..hist.counts().len())
                    .map(|i| {
                        let model = result.curves.iter().map(|curve| curve[i]).sum::<f64>();
                        (hist.counts()[i] - model).powi(2)
                    })
                    .collect();
                let table = self.bins("(count − model)²", "", &squares, self.work.squares);
                self.math.tables.push(table);
                root_mean_square(&mut self.math, self.work.squares, squares.len(), result.rmsd);
                self.math.notes.push(self.shape());
            }
            N::OnScale => {
                let events = events_input(
                    self.arguments.sample,
                    self.arguments.population,
                    self.fit.binned.events,
                );
                math_fit::on_scale(&mut self.math, events, &self.fit.binned, self.fit.ends);
            }
            _ => self.index(number),
        }
        if matches!(
            number,
            N::Percent | N::Count | N::Mean | N::Ratio | N::Cv | N::Rmsd
        ) {
            self.math.notes.push(NOT_COMPARED.into());
        }
    }
}

impl Session {
    /// The math behind one number of a proliferation model.
    pub fn proliferation_math(&self, arguments: &ProliferationMathArgs) -> Result<Math, AppError> {
        let analysis = &arguments.analysis;
        let fit = self.dye_fit(analysis)?;
        let of = arguments.generation;
        let generation = *fit
            .work
            .result
            .generations
            .get(of)
            .ok_or_else(|| AppError::invalid(format!("The model has no generation {of}.")))?;
        let what = match arguments.number {
            N::Percent => format!("Percent in generation {of}"),
            N::Count => format!("Events in generation {of}"),
            N::Mean => format!("Peak of generation {of}"),
            N::DivisionIndex => "Division index".into(),
            N::ProliferationIndex => "Proliferation index".into(),
            N::PercentDivided => "Percent divided".into(),
            N::ExpansionIndex => "Expansion index".into(),
            N::ReplicationIndex => "Replication index".into(),
            N::Ratio => "Peak ratio".into(),
            N::Cv => "CV of every peak, percent".into(),
            N::Rmsd => "RMSD of the proliferation model".into(),
            N::OnScale => "Events on the histogram".into(),
        };
        let mut writer = Writer {
            arguments: analysis,
            fit: &fit,
            work: &fit.work,
            math: Math {
                title: format!("{what}, {}", called(&fit.sample, analysis.parameter)),
                place: place(&fit.sample, analysis.population.map(PopulationId)),
                ..Math::default()
            },
        };
        writer.write(arguments.number, generation);
        Ok(writer.math)
    }
}
