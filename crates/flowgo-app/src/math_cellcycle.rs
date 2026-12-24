//! The math behind the cell cycle window's numbers (`math.cellcycle`): the
//! phases' shares, the two peaks, the RMSD and the events on the scale.
//!
//! The command takes the arguments of `platforms.cellcycle` and the number,
//! fits the model again as that command does, and puts the working
//! (`flowgo_platforms::cell_cycle::work`) into words.

use flowgo_gate::PopulationId;
use flowgo_platforms::cell_cycle::{CycleWork, Model};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::cellcycle::{CellCycleArgs, CycleFit};
use crate::error::AppError;
use crate::math::{Math, MathTable, Open, called, input, names, num, opens, place, row, step, total};
use crate::math_fit::{self, Number, SEARCH, bins, events_input, numbers, root_mean_square, same};
use crate::session::Session;

/// The arguments of `math.cellcycle`: one number of a cell cycle.
#[derive(Debug, Deserialize)]
pub struct CellCycleMathArgs {
    /// The analysis, as `platforms.cellcycle` takes it.
    #[serde(flatten)]
    pub analysis: CellCycleArgs,
    /// Which number.
    pub number: CellCycleNumber,
}

/// A number of a cell cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CellCycleNumber {
    /// The share in G0/G1.
    G1Percent,
    /// The share in S.
    SPercent,
    /// The share in G2/M.
    G2Percent,
    /// Events in G0/G1.
    G1Count,
    /// Events in S.
    SCount,
    /// Events in G2/M.
    G2Count,
    /// The mean of the G0/G1 peak.
    G1Mean,
    /// The mean of the G2/M peak.
    G2Mean,
    /// The standard deviation of the G0/G1 peak.
    G1Sd,
    /// The standard deviation of the G2/M peak.
    G2Sd,
    /// The CV of the G0/G1 peak.
    G1Cv,
    /// The CV of the G2/M peak.
    G2Cv,
    /// The G2 mean over the G1 mean.
    Ratio,
    /// The root mean square of observed minus modelled counts.
    Rmsd,
    /// Events on the histogram's scale.
    OnScale,
}

use CellCycleNumber as N;

const G1: &str = "G0/G1";
const G2: &str = "G2/M";
const NOT_COMPARED: &str = "FlowGo's cell cycle numbers have not been compared with FlowJo's. The fit divides by the count so that tall bins do not outweigh the others. That is FlowGo's choice: FlowJo's documentation does not say what it does.";
const NOT_COUNTED: &str = "These are events of the model, not counted cells, so they are not whole numbers. Debris under the G0/G1 peak and clumps over the G2/M peak are in no phase and not in the total.";
const PEAK: &str = "A peak has in each bin its events × the share of a normal curve, with the peak's mean and SD, that lies between the edges of the bin.";
const S_CURVE: &str = "S phase has c0 + c1 × u + c2 × u² events for each unit of u, never below 0. u goes from 0 at the G0/G1 mean to 1 at the G2/M mean. Each part of it is spread out by a normal curve whose SD goes from that of G0/G1 to that of G2/M.";

struct Writer<'a> {
    arguments: &'a CellCycleArgs,
    fit: &'a CycleFit,
    work: &'a CycleWork,
    math: Math,
}

impl Writer<'_> {
    fn open(&self, number: N) -> Option<Open> {
        Some(same(
            "math.cellcycle",
            self.arguments,
            json!({ "number": number }),
        ))
    }

    /// Another number of the analysis, as an input that opens to its math.
    fn takes(&mut self, name: &str, value: f64, number: N) {
        let open = self.open(number);
        self.math.inputs.push(opens(name, value, open));
    }

    fn percent(&mut self, phase: &str, count: f64, percent: f64) {
        let (g1, s, g2) = (
            self.work.result.g1.count,
            self.work.result.s_count,
            self.work.result.g2.count,
        );
        self.math.formula = format!("100 × {phase} events ÷ ({G1} events + S events + {G2} events)");
        self.takes(&format!("{G1} events"), g1, N::G1Count);
        self.takes("S events", s, N::SCount);
        self.takes(&format!("{G2} events"), g2, N::G2Count);
        self.math.steps.push(step(
            "Events of the three phases",
            format!("{} + {} + {}", num(g1), num(s), num(g2)),
            self.work.total,
        ));
        self.math.steps.push(step(
            "",
            format!("100 × {} ÷ {}", num(count), num(self.work.total)),
            percent,
        ));
        self.math.result = Some(num(percent));
        self.math.notes.push(NOT_COUNTED.into());
        if self.work.result.model == Model::Watson {
            self.math
                .notes
                .push("Watson counts S phase cells that lie under a peak with that peak, so it reads S lower than Dean-Jett-Fox when S reaches into the peaks.".into());
        }
    }

    /// The numbers of the model and the bins they were fitted to.
    fn fitted(&mut self) {
        let (work, result) = (self.work, &self.work.result);
        let mut rows = vec![
            Number::new("G0/G1 events", result.g1.count, Some(work.g1_count), ""),
            Number::new("G0/G1 mean", result.g1.mean, Some(work.g1_mean), ""),
            Number::new("G0/G1 SD", result.g1.sd, Some(work.g1_sd), ""),
            Number::new("G2/M events", result.g2.count, Some(work.g2_count), ""),
            Number::new("G2/M mean", result.g2.mean, work.g2_mean, "from G0/G1"),
            Number::new("G2/M SD", result.g2.sd, work.g2_sd, "from G0/G1"),
        ];
        for (name, s) in ["S, c0", "S, c1", "S, c2"]
            .iter()
            .zip(work.s_numbers.iter().flatten())
        {
            rows.push(Number::new(name, s.value, Some(*s), ""));
        }
        self.math.tables.push(numbers(rows));

        let (hist, curves) = (&self.fit.hist, &result.curves);
        let with_s = work.s_numbers.is_some();
        let which = match work.edges {
            Some((low, high)) => format!(
                "Watson fits the two peaks where S phase hardly reaches: the bins whose middle is at {} or lower, and those at {} or higher.",
                num(low),
                num(high)
            ),
            None => "Dean-Jett-Fox fits every bin from four SDs under the G0/G1 peak to four over the G2/M peak, as they were at the start.".to_owned(),
        };
        let mut columns = vec!["From", "Count", G1, G2];
        if with_s {
            columns.push("S");
        }
        columns.push("(count − model)² ÷ count");
        let terms: std::collections::HashMap<usize, f64> = work
            .fitted
            .iter()
            .copied()
            .zip(work.terms.iter().copied())
            .collect();
        self.math.tables.push(bins(
            "The bins of the fit",
            format!(
                "{which} The model is the phases of the bin added up. A bin with no events is divided by 1."
            ),
            &columns,
            work.fitted.iter().copied(),
            |i| {
                let mut cells = vec![hist.edge(i), hist.counts()[i], curves.g1[i], curves.g2[i]];
                if with_s {
                    cells.push(curves.s[i]);
                }
                cells.push(terms[&i]);
                cells
            },
            work.sum,
        ));
        self.math.notes.push(PEAK.into());
        if with_s {
            self.math.notes.push(S_CURVE.into());
        }
        self.math.notes.push(self.start().to_owned());
    }

    /// Where the search began.
    fn start(&self) -> &'static str {
        match (
            self.arguments.g1_range,
            self.arguments.g2_range,
            self.arguments.g2_g1_ratio,
        ) {
            (None, None, None) => {
                "The G0/G1 mean starts at the highest point of the histogram, averaged over five bins and without its lowest twentieth, where debris is. The G2/M mean starts at the highest point from 1.75 to 2.25 times that."
            }
            (None, None, Some(_)) => {
                "The G0/G1 mean starts at the highest point of the histogram, averaged over five bins and without its lowest twentieth, where debris is."
            }
            _ => {
                "A peak's mean starts at the highest point of the histogram, averaged over five bins, where the settings say to look for it."
            }
        }
    }

    /// A number that only the fit gives.
    fn searched(&mut self, value: f64) {
        self.math.formula = if self.work.s_numbers.is_some() {
            format!(
                "The model is {G1} + S + {G2}, with the numbers that bring it closest to the histogram: the smallest sum of (count − model)² ÷ count"
            )
        } else {
            format!(
                "The model is {G1} + {G2}, with the numbers that bring it closest to the outer edges of the two peaks: the smallest sum of (count − model)² ÷ count"
            )
        };
        self.fitted();
        self.math
            .steps
            .push(step("Found by trying, not by a formula", SEARCH.into(), value));
        self.math.result = Some(num(value));
    }

    fn s_count(&mut self) {
        let result = &self.work.result;
        let value = result.s_count;
        if self.work.s_numbers.is_some() {
            self.math.formula = "The curve c0 + c1 × u + c2 × u² added up from u = 0 to 1".into();
            for (name, number) in ["c0", "c1", "c2"]
                .iter()
                .zip(self.work.s_numbers.iter().flatten())
            {
                self.math.inputs.push(input(*name, num(number.value)));
            }
            let count = self.work.s_slices.len();
            self.math.tables.push(MathTable {
                title: "S phase in slices".into(),
                about: format!(
                    "The curve at the middle of each slice, or 0 where it is negative, ÷ {count}, the slices."
                ),
                columns: names(&["Slice", "u", "Curve", "Events"]),
                rows: self
                    .work
                    .s_slices
                    .iter()
                    .enumerate()
                    .map(|(i, slice)| {
                        row(
                            vec![
                                (i + 1).to_string(),
                                num(slice.u),
                                num(slice.density),
                                num(slice.events),
                            ],
                            None,
                        )
                    })
                    .collect(),
                totals: vec![total("Added up", 4, &[value])],
            });
            self.fitted();
        } else {
            self.math.formula =
                format!("What is left of each bin between the two means: count − {G1} − {G2}, or 0 if less");
            self.takes(&format!("{G1} mean"), result.g1.mean, N::G1Mean);
            self.takes(&format!("{G2} mean"), result.g2.mean, N::G2Mean);
            let (hist, curves) = (&self.fit.hist, &result.curves);
            self.math.tables.push(bins(
                "The bins between the two means",
                format!(
                    "The bins whose middle lies between the two means. {G1} and {G2} are what each peak has in the bin."
                ),
                &["From", "Count", G1, G2, "Left for S"],
                (0..hist.counts().len()).filter(|&i| {
                    let x = hist.center(i);
                    x > result.g1.mean && x < result.g2.mean
                }),
                |i| {
                    vec![
                        hist.edge(i),
                        hist.counts()[i],
                        curves.g1[i],
                        curves.g2[i],
                        curves.s[i],
                    ]
                },
                value,
            ));
            self.math.notes.push(PEAK.into());
        }
        self.math.steps.push(step(
            "Added up",
            "the sum under the last column of the first table".into(),
            value,
        ));
        self.math.result = Some(num(value));
    }

    fn rmsd(&mut self) {
        let (work, result) = (self.work, &self.work.result);
        let (hist, curves) = (&self.fit.hist, &result.curves);
        self.math.formula = "Square root of the mean over the bins of (count − model)²".into();
        self.math.tables.push(bins(
            "The bins of the model",
            format!(
                "The bins whose middle lies from {} to {}. The model is the three phases added up.",
                num(result.fit_range.0),
                num(result.fit_range.1)
            ),
            &["From", "Count", G1, "S", G2, "(count − model)²"],
            work.modelled.iter().copied(),
            |i| {
                let (count, g1, s, g2) = (hist.counts()[i], curves.g1[i], curves.s[i], curves.g2[i]);
                vec![hist.edge(i), count, g1, s, g2, (count - g1 - g2 - s).powi(2)]
            },
            work.squares,
        ));
        root_mean_square(&mut self.math, work.squares, work.modelled.len(), result.rmsd);
        self.math.notes.push(PEAK.into());
        if work.s_numbers.is_some() {
            self.math.notes.push(S_CURVE.into());
        } else {
            self.math.notes.push("Watson's S phase is what the peaks leave between their means, so the bins there match unless the peaks have more than was counted.".into());
        }
    }

    fn write(&mut self, number: N) {
        let result = &self.work.result;
        let (g1, g2) = (result.g1, result.g2);
        match number {
            N::G1Percent => self.percent(G1, g1.count, g1.percent),
            N::SPercent => self.percent("S", result.s_count, result.s_percent),
            N::G2Percent => self.percent(G2, g2.count, g2.percent),
            N::G1Count => self.searched(g1.count),
            N::G2Count => self.searched(g2.count),
            N::G1Mean => self.searched(g1.mean),
            N::G1Sd => self.searched(g1.sd),
            N::SCount => self.s_count(),
            N::G2Mean => match self.arguments.g2_g1_ratio {
                Some(ratio) => {
                    self.math.formula = format!("{G1} mean × the ratio fixed in the settings");
                    self.takes(&format!("{G1} mean"), g1.mean, N::G1Mean);
                    self.math.inputs.push(input("Ratio, fixed", num(ratio)));
                    let text = format!("{} × {}", num(ratio), num(g1.mean));
                    self.math.steps.push(step("", text, g2.mean));
                    self.math.result = Some(num(g2.mean));
                }
                None => self.searched(g2.mean),
            },
            N::G2Sd if self.arguments.equal_cv => {
                self.math.formula =
                    format!("{G1} SD × {G2} mean ÷ {G1} mean, since both peaks were given the same CV");
                self.takes(&format!("{G1} SD"), g1.sd, N::G1Sd);
                self.takes(&format!("{G1} mean"), g1.mean, N::G1Mean);
                self.takes(&format!("{G2} mean"), g2.mean, N::G2Mean);
                let text = format!("{} × {} ÷ {}", num(g1.sd), num(g2.mean), num(g1.mean));
                self.math.steps.push(step("", text, g2.sd));
                self.math.result = Some(num(g2.sd));
            }
            N::G2Sd => self.searched(g2.sd),
            N::G1Cv | N::G2Cv => {
                let (phase, peak, sd, mean) = if number == N::G1Cv {
                    (G1, g1, N::G1Sd, N::G1Mean)
                } else {
                    (G2, g2, N::G2Sd, N::G2Mean)
                };
                self.math.formula = "100 × SD ÷ mean of the peak".into();
                self.takes(&format!("{phase} SD"), peak.sd, sd);
                self.takes(&format!("{phase} mean"), peak.mean, mean);
                let text = format!("100 × {} ÷ {}", num(peak.sd), num(peak.mean));
                self.math.steps.push(step("", text, peak.cv));
                self.math.result = Some(num(peak.cv));
            }
            N::Ratio => {
                self.math.formula = format!("{G2} mean ÷ {G1} mean");
                self.takes(&format!("{G2} mean"), g2.mean, N::G2Mean);
                self.takes(&format!("{G1} mean"), g1.mean, N::G1Mean);
                let text = format!("{} ÷ {}", num(g2.mean), num(g1.mean));
                self.math.steps.push(step("", text, result.g2_g1_ratio));
                self.math.result = Some(num(result.g2_g1_ratio));
                if let Some(ratio) = self.arguments.g2_g1_ratio {
                    self.math
                        .notes
                        .push(format!("The settings fix it at {}.", num(ratio)));
                }
            }
            N::Rmsd => self.rmsd(),
            N::OnScale => {
                let events = events_input(
                    self.arguments.sample,
                    self.arguments.population,
                    self.fit.binned.events,
                );
                let ends = (self.fit.hist.lo(), self.fit.hist.hi());
                math_fit::on_scale(&mut self.math, events, &self.fit.binned, ends);
            }
        }
        if number != N::OnScale {
            self.math.notes.push(NOT_COMPARED.into());
        }
    }
}

impl Session {
    /// The math behind one number of a cell cycle.
    pub fn cell_cycle_math(&self, arguments: &CellCycleMathArgs) -> Result<Math, AppError> {
        let analysis = &arguments.analysis;
        let fit = self.cycle_fit(analysis)?;
        let what = match arguments.number {
            N::G1Percent => "Percent in G0/G1",
            N::SPercent => "Percent in S",
            N::G2Percent => "Percent in G2/M",
            N::G1Count => "Events in G0/G1",
            N::SCount => "Events in S",
            N::G2Count => "Events in G2/M",
            N::G1Mean => "Mean of the G0/G1 peak",
            N::G2Mean => "Mean of the G2/M peak",
            N::G1Sd => "SD of the G0/G1 peak",
            N::G2Sd => "SD of the G2/M peak",
            N::G1Cv => "CV of the G0/G1 peak",
            N::G2Cv => "CV of the G2/M peak",
            N::Ratio => "G2/G1 ratio",
            N::Rmsd => "RMSD of the cell cycle model",
            N::OnScale => "Events on the histogram",
        };
        let model = match fit.work.result.model {
            Model::Watson => "Watson",
            Model::DeanJettFox => "Dean-Jett-Fox",
        };
        let mut writer = Writer {
            arguments: analysis,
            fit: &fit,
            work: &fit.work,
            math: Math {
                title: format!("{what}, {}", called(&fit.sample, analysis.parameter)),
                place: format!(
                    "{} · {model}",
                    place(&fit.sample, analysis.population.map(PopulationId))
                ),
                ..Math::default()
            },
        };
        writer.write(arguments.number);
        Ok(writer.math)
    }
}
