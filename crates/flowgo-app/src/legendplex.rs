//! The LEGENDplex screen: analyte concentrations from bead-based multiplex immunoassays
//! (`flowgo-legendplex`).
//!
//! The setup (kit panel, standard dilution, standard and sample wells, settings) is stored in
//! the journal under [`LEGENDPLEX_KIND`] as one JSON object, beside where each well's bead
//! values come from, so every change is a step of undo.
//!
//! Each well gets its bead statistics from one of two sources:
//! - Auto: [`identify_beads`] gates Beads A and B on scatter and each bead ID on the
//!   classification channel, on the well's events streamed from the cache (within a parent
//!   population when one is chosen), and [`bead_stat`] takes each bead's median reporter.
//! - Gates: a FlowGo gate per analyte; the reporter's median and the gate's count come from
//!   `stats.compute`'s path.
//!
//! A well is placed by `$WELLID` or by the well its file name starts with. A sample that
//! cannot be measured leaves its well empty and says why, so one bad well never stops the
//! analysis.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, PoisonError};

use flowgo_gate::{CHUNK_EVENTS, PopulationId};
use flowgo_legendplex::{
    BeadEvents, BeadGates, BeadSet, BeadStat, Identified, Measurements, Results, Setup, analyze, apply_gates,
    bead_stat, identify_beads, write_results,
};
use serde::{Deserialize, Serialize};

use crate::analysis::{Sampled, StatArgs};
use crate::error::AppError;
use crate::gating::StatSpec;
use crate::plate::{well_of_name, well_position};
use crate::plot::{blocks, check_mask, read_error, selected};
use crate::qfacs::{find_population, population_paths};
use crate::session::{Session, WorkspaceState, run};

/// The journal kind the setup is stored under.
pub const LEGENDPLEX_KIND: &str = "legendplex.setup";

const KEY: &str = "1";

/// Where each well's bead statistics come from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BeadSource {
    /// FlowGo finds the beads itself on scatter and the classification channel.
    #[default]
    Auto,
    /// A FlowGo gate per analyte.
    Gates,
}

/// The parameters automatic bead identification reads, by name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Channels {
    /// Forward scatter.
    pub fsc: String,
    /// Side scatter.
    pub ssc: String,
    /// The bead ID dye (APC on most cytometers).
    pub classification: String,
    /// The reporter (PE).
    pub reporter: String,
}

impl Default for Channels {
    fn default() -> Self {
        Channels {
            fsc: "FSC-A".into(),
            ssc: "SSC-A".into(),
            classification: "APC-A".into(),
            reporter: "PE-A".into(),
        }
    }
}

/// What the workspace stores for the LEGENDplex screen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LegendplexConfig {
    /// The kit panel, the standards, the sample wells and the settings.
    pub setup: Setup,
    /// Where the bead statistics come from.
    pub source: BeadSource,
    /// The parameters, by name; with gates only the reporter is used.
    pub channels: Channels,
    /// Auto: the population the beads are found in, a name or path; empty for every event.
    pub parent: String,
    /// Gates: the gate of each analyte, by analyte name, a gate name or path.
    pub gates: BTreeMap<String, String>,
    /// The samples to place on the plate. Empty: every sample.
    pub samples: Vec<u64>,
    /// Auto: bead gates set by hand (or stamped from another well), by well; they take the
    /// place of the automatic gates there.
    pub edited_gates: BTreeMap<String, BeadGates>,
    /// Wells whose gates were looked at and marked reviewed.
    pub reviewed: Vec<String>,
}

/// The arguments of `legendplex.events`.
#[derive(Debug, Deserialize)]
pub struct EventsArgs {
    /// The sample.
    pub sample: u64,
    /// Its well in the setup, whose edited gates apply.
    pub well: String,
}

/// A well's events for reviewing its bead gates: log10 values, at most [`REVIEW_EVENTS`].
#[derive(Debug, Serialize)]
pub struct WellEvents {
    /// log10 forward scatter.
    pub fsc: Vec<f32>,
    /// log10 side scatter.
    pub ssc: Vec<f32>,
    /// log10 classification channel.
    pub classification: Vec<f32>,
    /// Events read (before thinning).
    pub events: usize,
    /// The gates in use: edited, or found automatically.
    pub gates: BeadGates,
    /// Whether the gates were edited.
    pub edited: bool,
}

/// The most events `legendplex.events` returns.
pub const REVIEW_EVENTS: usize = 6000;

/// What `legendplex.get` and `legendplex.set` answer.
#[derive(Debug, Clone, Serialize)]
pub struct LegendplexView {
    /// The setup, or an empty one.
    pub config: LegendplexConfig,
    /// True when the workspace holds a setup.
    pub stored: bool,
    /// Every population path of the workspace's samples (names joined by `/`).
    pub populations: Vec<String>,
    /// Every parameter name of the workspace's samples.
    pub parameters: Vec<String>,
    /// False when there was nothing to do.
    pub done: bool,
    /// The step's label, as the Edit menu shows it.
    pub label: Option<String>,
    /// The workspace after the step.
    pub state: Option<WorkspaceState>,
}

/// The arguments of `legendplex.set`.
#[derive(Debug, Deserialize)]
pub struct SetArgs {
    /// The whole setup.
    pub config: LegendplexConfig,
    /// The step's label.
    #[serde(default)]
    pub label: Option<String>,
}

/// The arguments of `legendplex.export`.
#[derive(Debug, Deserialize)]
pub struct FileArgs {
    /// The workbook to write.
    pub path: String,
}

/// How one sample was used.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SampleUse {
    /// The sample's id.
    pub sample: u64,
    /// Its name.
    pub name: String,
    /// The well, as the setup names it.
    pub well: Option<String>,
    /// "used", or why not.
    pub used: String,
}

/// What `legendplex.run` answers.
#[derive(Debug, Clone, Serialize)]
pub struct RunReply {
    /// The analysis.
    pub results: Results,
    /// The bead statistics per well and analyte.
    pub measurements: Measurements,
    /// Auto: where the gates fell in each well, and the events left unassigned.
    pub gates: BTreeMap<String, (BeadGates, usize)>,
    /// How every sample was used.
    pub samples: Vec<SampleUse>,
    /// Why wells have no values.
    pub problems: Vec<String>,
}

/// The last run, kept so that the math of a number on the screen is of that
/// number, whatever changed since.
#[derive(Debug)]
pub(crate) struct LastRun {
    /// The workspace's revision when it started.
    pub(crate) revision: u64,
    /// The setup it used.
    pub(crate) config: LegendplexConfig,
    /// What it gave.
    pub(crate) reply: RunReply,
}

/// What `legendplex.export` answers.
#[derive(Debug, Clone, Serialize)]
pub struct ExportReply {
    /// The workbook written.
    pub path: String,
    /// Analytes in it.
    pub analytes: usize,
    /// Wells in it.
    pub wells: usize,
    /// Why wells have no values.
    pub problems: Vec<String>,
}

fn stored(open: &crate::session::Open) -> Result<Option<LegendplexConfig>, AppError> {
    match open.file.get(LEGENDPLEX_KIND, KEY)? {
        Some(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| {
            AppError::new(
                "damaged",
                "The workspace holds a LEGENDplex setup that this FlowGo cannot read.",
            )
        }),
        None => Ok(None),
    }
}

/// The well of a sample, as a (row, column) from 0.
fn sample_well(sample: &Sampled) -> Option<(u32, u32)> {
    sample
        .record
        .well()
        .and_then(well_position)
        .or_else(|| well_of_name(&sample.record.name).and_then(well_position))
}

/// A plate row letter from 0: A, B, … Z, then AA.
fn well_row(row: u32) -> String {
    if row < 26 {
        char::from(b'A' + row as u8).to_string()
    } else {
        format!("{}{}", well_row(row / 26 - 1), well_row(row % 26))
    }
}

/// A well's statistic per analyte name, and the beads it lacks.
type WellStats = (BTreeMap<String, BeadStat>, Vec<String>);

/// The analyte names of each bead (set, ID).
type BeadNames = BTreeMap<(BeadSet, u32), Vec<String>>;

/// The beads of the panel and the analyte names of each.
fn panel(setup: &Setup) -> (Vec<(BeadSet, u32)>, BeadNames) {
    let mut names = BeadNames::new();
    for a in &setup.analytes {
        names.entry((a.set, a.bead_id)).or_default().push(a.name.clone());
    }
    (names.keys().copied().collect(), names)
}

/// One FCS file the plate can use, with what orders it.
#[derive(Debug, Clone, Serialize)]
pub struct LegendplexFile {
    /// Sample id.
    pub sample: u64,
    /// File name.
    pub name: String,
    /// Its well, as A1, from `$WELLID` or the file name.
    pub well: Option<String>,
    /// When it was acquired, as `YYYY-MM-DDTHH:MM:SS` from `$DATE` and `$BTIM`.
    pub acquired: Option<String>,
}

/// `$DATE` (`12-DEC-2026`, `2026-12-12` or `12/12/2026`, month first) and `$BTIM`
/// (`13:45:10`, with or without hundredths) as a sortable `YYYY-MM-DDTHH:MM:SS`.
fn acquired(date: Option<&str>, time: Option<&str>) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    let date = date?.trim();
    let parts: Vec<&str> = date.split(['-', '/', '.']).map(str::trim).collect();
    let (y, m, d): (u32, u32, u32) = match parts.as_slice() {
        [d, mon, y] if mon.chars().all(|c| c.is_ascii_alphabetic()) => {
            let up = mon.to_ascii_uppercase();
            let m = MONTHS.iter().position(|x| up.starts_with(x))? as u32 + 1;
            (y.parse().ok()?, m, d.parse().ok()?)
        }
        [y, m, d] if y.len() == 4 => (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?),
        [m, d, y] => (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?),
        _ => return None,
    };
    let y = if y < 100 { 2000 + y } else { y };
    let mut hms = [0u32; 3];
    if let Some(t) = time {
        for (k, v) in t.trim().split([':', '.']).take(3).enumerate() {
            hms[k] = v.trim().parse().ok()?;
        }
    }
    Some(format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        hms[0], hms[1], hms[2]
    ))
}

impl Session {
    /// The workspace's files with their wells and acquisition times, for laying out samples.
    pub fn legendplex_files(&self) -> Result<Vec<LegendplexFile>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(open
            .samples
            .iter()
            .map(|(id, r)| LegendplexFile {
                sample: *id,
                name: r.name.clone(),
                well: r
                    .well()
                    .and_then(well_position)
                    .or_else(|| well_of_name(&r.name).and_then(well_position))
                    .map(|(row, col)| format!("{}{}", well_row(row), col + 1)),
                acquired: acquired(r.value("$DATE"), r.value("$BTIM")),
            })
            .collect())
    }

    fn legendplex_view(
        &self,
        config: Option<LegendplexConfig>,
        step: Option<(bool, Option<String>, Option<WorkspaceState>)>,
    ) -> Result<LegendplexView, AppError> {
        let stored = config.is_some();
        let mut populations = BTreeSet::new();
        let mut parameters: Vec<String> = Vec::new();
        for row in self.samples()? {
            let Ok(sample) = self.sampled(row.id) else {
                continue;
            };
            population_paths(&sample, &mut populations);
            for name in &sample.names {
                if !parameters.contains(name) {
                    parameters.push(name.clone());
                }
            }
        }
        let (done, label, state) = step.unwrap_or((false, None, None));
        Ok(LegendplexView {
            config: config.unwrap_or_default(),
            stored,
            populations: populations.into_iter().collect(),
            parameters,
            done,
            label,
            state,
        })
    }

    fn legendplex_stored(&self) -> Result<Option<LegendplexConfig>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        stored(open)
    }

    /// The stored setup, with what the interface offers for its gates and parameters.
    pub fn legendplex_get(&self) -> Result<LegendplexView, AppError> {
        let config = self.legendplex_stored()?;
        self.legendplex_view(config, None)
    }

    /// Stores the setup as the interface sends it, as one step of undo.
    pub fn legendplex_set(&self, arguments: SetArgs) -> Result<LegendplexView, AppError> {
        let label = arguments
            .label
            .map(|l| l.trim().chars().take(80).collect::<String>())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| "Change LEGENDplex setup".to_owned());
        let config = arguments.config;
        let step = {
            let mut guard = self.lock();
            let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
            if stored(open)?.as_ref() == Some(&config) {
                (false, None, Some(open.state()?))
            } else {
                let bytes = serde_json::to_vec(&config)?;
                let step = run(open, |file| {
                    file.edit("legendplex.set", &label, |edit| {
                        edit.put(LEGENDPLEX_KIND, KEY, &bytes)?;
                        Ok(())
                    })
                })?;
                (step.is_some(), step.map(|s| s.label), Some(open.state()?))
            }
        };
        self.legendplex_view(Some(config), Some(step))
    }

    /// Measures every well of the stored setup and runs the analysis. The math of its numbers can
    /// then be asked for (`math.legendplex`).
    pub fn legendplex_run(&self) -> Result<RunReply, AppError> {
        let run = self.legendplex_measure()?;
        let reply = run.reply.clone();
        *self
            .last_legendplex
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(run));
        Ok(reply)
    }

    /// The last run of the open workspace.
    pub(crate) fn last_legendplex(&self) -> Result<Arc<LastRun>, AppError> {
        self.last_legendplex
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| AppError::invalid("Run the LEGENDplex analysis first."))
    }

    fn legendplex_measure(&self) -> Result<LastRun, AppError> {
        let (config, revision) = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            (stored(open)?, open.file.revision())
        };
        let config = config.ok_or_else(|| {
            AppError::invalid("The workspace has no LEGENDplex setup yet: add the kit panel first.")
        })?;
        let setup = &config.setup;
        // The setup's wells by position, so A1 and A01 are the same well.
        let mut wanted: BTreeMap<(u32, u32), String> = BTreeMap::new();
        let mut problems = Vec::new();
        for well in setup
            .standards
            .iter()
            .map(|s| &s.well)
            .chain(setup.samples.iter().map(|s| &s.well))
        {
            match well_position(well) {
                Some(p) => {
                    wanted.entry(p).or_insert_with(|| well.trim().to_owned());
                }
                None => problems.push(format!("{well} is not a well name, such as A1.")),
            }
        }
        let ids: Vec<u64> = if config.samples.is_empty() {
            self.samples()?.into_iter().map(|row| row.id).collect()
        } else {
            config.samples.clone()
        };
        let (beads, names) = panel(setup);
        let mut uses = Vec::new();
        let mut measurements = Measurements::new();
        let mut gates = BTreeMap::new();
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for id in ids {
            let sample = match self.sampled(id) {
                Ok(s) => s,
                Err(e) => {
                    problems.push(e.message);
                    continue;
                }
            };
            let name = sample.record.name.clone();
            let mut used = |well: Option<String>, text: String| {
                uses.push(SampleUse {
                    sample: id,
                    name: name.clone(),
                    well,
                    used: text,
                });
            };
            let Some(position) = sample_well(&sample) else {
                used(
                    None,
                    "no well: neither $WELLID nor the file name names one".into(),
                );
                continue;
            };
            let Some(well) = wanted.get(&position).cloned() else {
                used(None, "not in the setup".into());
                continue;
            };
            if let Some(first) = seen.get(&well) {
                used(
                    Some(well.clone()),
                    format!("left out: {first} is already well {well}"),
                );
                continue;
            }
            seen.insert(well.clone(), name.clone());
            let measured = match config.source {
                BeadSource::Auto => {
                    self.legendplex_auto(&sample, &config, &well, &beads, &names)
                        .map(|(stats, found)| {
                            gates.insert(well.clone(), found);
                            stats
                        })
                }
                BeadSource::Gates => self.legendplex_gates(&sample, &config),
            };
            match measured {
                Ok((stats, missing)) => {
                    for m in missing {
                        problems.push(format!("{well}: {m}"));
                    }
                    used(Some(well.clone()), "used".into());
                    measurements.insert(well, stats);
                }
                Err(e) => {
                    problems.push(format!("{well}: {}", e.message));
                    used(Some(well), e.message);
                }
            }
        }
        let results = analyze(setup, &measurements);
        let reply = RunReply {
            results,
            measurements,
            gates,
            samples: uses,
            problems,
        };
        Ok(LastRun {
            revision,
            config,
            reply,
        })
    }

    /// The four channels of a sample's events, within the parent population when one is set.
    fn legendplex_columns(
        &self,
        sample: &Sampled,
        config: &LegendplexConfig,
    ) -> Result<[Vec<f64>; 4], AppError> {
        let c = &config.channels;
        let mut wanted = [0usize; 4];
        for (k, channel) in [&c.fsc, &c.ssc, &c.classification, &c.reporter]
            .into_iter()
            .enumerate()
        {
            let channel = channel.trim();
            wanted[k] = sample.position(channel).ok_or_else(|| {
                AppError::not_found(format!(
                    "{} has no parameter named {channel}.",
                    sample.record.name
                ))
            })?;
            sample.check(wanted[k])?;
        }
        let parent = config.parent.trim();
        let (held, mut source) = if parent.is_empty() {
            (None, self.source(sample, &wanted)?)
        } else {
            let (held, source) = self.evaluate(sample, &wanted)?;
            (Some(held), source)
        };
        let mask = match &held {
            Some(held) => {
                let id = find_population(sample, parent)?;
                Some(held.mask(id).ok_or_else(|| sample.not_shown(id.0))?)
            }
            None => None,
        };
        use flowgo_gate::EventSource;
        let events = source.event_count();
        check_mask(mask, events)?;
        let of = mask.map_or(events, |m| m.count()) as usize;
        let mut columns: [Vec<f64>; 4] = std::array::from_fn(|_| Vec::with_capacity(of));
        let mut block = vec![0.0; CHUNK_EVENTS];
        let mut places = Vec::with_capacity(CHUNK_EVENTS);
        for (first, len) in blocks(0..events) {
            places.clear();
            selected(mask, first as usize, len, |place| places.push(place));
            if places.is_empty() {
                continue;
            }
            for (k, parameter) in wanted.iter().enumerate() {
                let xs = &mut block[..len];
                source.read(*parameter, first, xs).map_err(|e| read_error(&e))?;
                columns[k].extend(places.iter().map(|&p| xs[p]));
            }
        }
        Ok(columns)
    }

    /// A well's events, thinned, with its gates, for the gating review.
    pub fn legendplex_events(&self, arguments: &EventsArgs) -> Result<WellEvents, AppError> {
        let config = self.legendplex_stored()?.unwrap_or_default();
        let sample = self.sampled(arguments.sample)?;
        let columns = self.legendplex_columns(&sample, &config)?;
        let [fsc, ssc, classification, reporter] = &columns;
        let events = BeadEvents {
            fsc,
            ssc,
            classification,
            reporter,
        };
        let (gates, edited) = match config.edited_gates.get(&arguments.well) {
            Some(g) => (g.clone(), true),
            None => {
                let (beads, _) = panel(&config.setup);
                let found = identify_beads(events, &beads)
                    .ok_or_else(|| AppError::invalid("FlowGo found no bead populations in its events."))?;
                (found.gates, false)
            }
        };
        let n = fsc.len();
        let step = n.div_ceil(REVIEW_EVENTS).max(1);
        let thin = |v: &Vec<f64>| -> Vec<f32> {
            v.iter()
                .step_by(step)
                .map(|x| x.max(1.0).log10() as f32)
                .collect()
        };
        Ok(WellEvents {
            fsc: thin(fsc),
            ssc: thin(ssc),
            classification: thin(classification),
            events: n,
            gates,
            edited,
        })
    }

    /// Finds the beads of a well: with its edited gates, or automatically.
    pub(crate) fn legendplex_beads(
        &self,
        sample: &Sampled,
        config: &LegendplexConfig,
        well: &str,
    ) -> Result<Identified, AppError> {
        let (beads, _) = panel(&config.setup);
        if beads.is_empty() {
            return Err(AppError::invalid("The kit panel lists no analytes."));
        }
        let columns = self.legendplex_columns(sample, config)?;
        let [fsc, ssc, classification, reporter] = &columns;
        let events = BeadEvents {
            fsc,
            ssc,
            classification,
            reporter,
        };
        match config.edited_gates.get(well) {
            Some(gates) => Ok(apply_gates(events, gates, &beads)),
            None => identify_beads(events, &beads)
                .ok_or_else(|| AppError::invalid("FlowGo found no bead populations in its events.")),
        }
    }

    fn legendplex_auto(
        &self,
        sample: &Sampled,
        config: &LegendplexConfig,
        well: &str,
        beads: &[(BeadSet, u32)],
        names: &BeadNames,
    ) -> Result<(WellStats, (BeadGates, usize)), AppError> {
        let found = self.legendplex_beads(sample, config, well)?;
        let mut stats = BTreeMap::new();
        for (set, id, values) in &found.beads {
            for name in names.get(&(*set, *id)).into_iter().flatten() {
                stats.insert(name.clone(), bead_stat(values));
            }
        }
        let missing = beads
            .iter()
            .filter(|b| !found.beads.iter().any(|(s, i, _)| (*s, *i) == **b))
            .map(|(s, i)| format!("bead {s:?}{i} not found"))
            .collect();
        Ok(((stats, missing), (found.gates, found.unassigned)))
    }

    /// The reporter median and count of each analyte's gate in one well.
    fn legendplex_gates(
        &self,
        sample: &Sampled,
        config: &LegendplexConfig,
    ) -> Result<(BTreeMap<String, BeadStat>, Vec<String>), AppError> {
        let reporter = config.channels.reporter.trim();
        let position = sample.position(reporter).ok_or_else(|| {
            AppError::not_found(format!(
                "{} has no parameter named {reporter}.",
                sample.record.name
            ))
        })?;
        let mut stats = BTreeMap::new();
        let mut missing = Vec::new();
        for analyte in &config.setup.analytes {
            let gate = config.gates.get(&analyte.name).map_or("", |g| g.trim());
            if gate.is_empty() {
                missing.push(format!("{} has no gate chosen", analyte.name));
                continue;
            }
            let id: PopulationId = match find_population(sample, gate) {
                Ok(id) => id,
                Err(e) => {
                    missing.push(e.message);
                    continue;
                }
            };
            let reply = self.statistics(&StatArgs {
                sample: sample.id,
                off_scale: false,
                requests: vec![
                    StatSpec {
                        population: Some(id.0),
                        stat: "median".into(),
                        parameter: Some(position),
                        percentile: None,
                        of: None,
                    },
                    StatSpec {
                        population: Some(id.0),
                        stat: "count".into(),
                        parameter: None,
                        percentile: None,
                        of: None,
                    },
                ],
            })?;
            let count = reply.values.get(1).copied().flatten().unwrap_or(0.0);
            stats.insert(
                analyte.name.clone(),
                BeadStat {
                    mfi: reply.values.first().copied().flatten().unwrap_or(f64::NAN),
                    count: count.max(0.0) as usize,
                },
            );
        }
        Ok((stats, missing))
    }

    /// Runs the analysis and writes the results workbook.
    pub fn legendplex_export(&self, arguments: &FileArgs) -> Result<ExportReply, AppError> {
        let LastRun { config, reply, .. } = self.legendplex_measure()?;
        let mut path = PathBuf::from(&arguments.path);
        if path.extension().is_none() {
            path.set_extension("xlsx");
        }
        write_results(&config.setup, &reply.results, &path)
            .map_err(|e| AppError::new("io", format!("Could not write {}: {e}", path.display())))?;
        Ok(ExportReply {
            path: path.to_string_lossy().into_owned(),
            analytes: reply.results.analytes.len(),
            wells: reply.results.wells.len(),
            problems: reply.problems,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_acquisition_times() {
        assert_eq!(
            acquired(Some("12-DEC-2026"), Some("13:45:10.25")).as_deref(),
            Some("2026-12-12T13:45:10")
        );
        assert_eq!(
            acquired(Some("2026-01-02"), Some("08:05:00")).as_deref(),
            Some("2026-01-02T08:05:00")
        );
        assert_eq!(
            acquired(Some("1/2/26"), None).as_deref(),
            Some("2026-01-02T00:00:00")
        );
        assert_eq!(acquired(None, Some("08:00:00")), None);
        assert_eq!(well_row(0), "A");
        assert_eq!(well_row(7), "H");
    }
}
