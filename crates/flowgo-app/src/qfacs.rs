//! The qFACS screen: antigens per cell from Quantibrite PE beads (`flowgo-qfacs`).
//!
//! The setup (experiment, beads, reagents, cell lines, plates, layout) is stored in the
//! journal under [`QFACS_KIND`] as one JSON object, beside where each plate's samples and
//! each bead run's bead sample come from, so importing or changing it is a step of undo.
//!
//! A run measures what the analysis needs through FlowGo's own gates, the same way
//! `stats.compute` does: for every well of the layout, the live gate's event count and the
//! geometric mean of the PE parameter in it; for every bead run, the PE geometric mean in each
//! of its four bead gates. A well is placed by `$WELLID` or by the well its file name starts
//! with. A sample that cannot be measured leaves its well empty and says why, so one bad well
//! never stops the analysis.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use flowgo_gate::PopulationId;
use flowgo_qfacs::{
    Issue, Measurements, ROWS, ReportInfo, Results, Setup, WellStat, analyze, expand_wells, read_setup,
    validate, well_name, write_blank_setup, write_results,
};
use serde::{Deserialize, Serialize};

use crate::analysis::{Sampled, StatArgs};
use crate::error::AppError;
use crate::gating::StatSpec;
use crate::plate::{well_of_name, well_position};
use crate::session::{SampleRow, Session, WorkspaceState, run};

/// The journal kind of the qFACS setup.
pub const QFACS_KIND: &str = "qfacs.setup";
/// The one key it is stored under.
pub(crate) const KEY: &str = "1";
/// The bead gates' names in the qFACS bead export, Low to High.
pub const BEAD_GATES: [&str; 4] = ["Low", "Med Low", "Med High", "High"];

/// Where a plate's wells come from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlateSamples {
    /// Plate ID of the setup.
    pub plate_id: String,
    /// The samples of the plate. Empty: the samples whose plate keyword is the plate ID,
    /// or, with one plate in the setup, every sample.
    pub samples: Vec<u64>,
}

/// Where a bead run's gMFIs come from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BeadSource {
    /// Bead run ID of the setup.
    pub bead_run: String,
    /// The bead sample. None: the first sample that has all four bead gates.
    pub sample: Option<u64>,
    /// The Low, Med-Low, Med-High and High bead gates, each a name or a path such as `Beads/Low`.
    pub gates: [String; 4],
}

impl Default for BeadSource {
    fn default() -> Self {
        BeadSource {
            bead_run: String::new(),
            sample: None,
            gates: BEAD_GATES.map(str::to_owned),
        }
    }
}

/// The stored qFACS setup.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QfacsConfig {
    /// Format version.
    pub v: u32,
    /// The analysis setup.
    pub setup: Setup,
    /// The workbook the setup was imported from, by file name.
    pub source: String,
    /// Each plate's samples.
    pub plates: Vec<PlateSamples>,
    /// Each bead run's bead sample and gates.
    pub beads: Vec<BeadSource>,
}

impl QfacsConfig {
    /// One entry per plate and bead run of the setup, keeping what was chosen for each.
    fn fitted(mut self) -> Self {
        self.v = 1;
        self.plates = self
            .setup
            .plates
            .iter()
            .map(|p| {
                self.plates
                    .iter()
                    .find(|q| q.plate_id == p.plate_id)
                    .cloned()
                    .unwrap_or_else(|| PlateSamples {
                        plate_id: p.plate_id.clone(),
                        samples: Vec::new(),
                    })
            })
            .collect();
        self.beads = self
            .setup
            .beads
            .iter()
            .map(|b| {
                self.beads
                    .iter()
                    .find(|q| q.bead_run == b.bead_run)
                    .cloned()
                    .unwrap_or_else(|| BeadSource {
                        bead_run: b.bead_run.clone(),
                        ..BeadSource::default()
                    })
            })
            .collect();
        self
    }
}

/// The reply of `qfacs.get`, `qfacs.set` and `qfacs.import`.
#[derive(Debug, Clone, Serialize)]
pub struct QfacsView {
    /// The setup, or an empty one.
    pub config: QfacsConfig,
    /// True when the workspace holds a setup.
    pub stored: bool,
    /// What is wrong with the setup, from reading the workbook and checking it.
    pub issues: Vec<Issue>,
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

/// The arguments of `qfacs.set`.
#[derive(Debug, Deserialize)]
pub struct SetArgs {
    /// The setup to store.
    pub config: QfacsConfig,
    /// The step's label.
    #[serde(default)]
    pub label: Option<String>,
}

/// The arguments of `qfacs.import`, `qfacs.template` and `qfacs.export`.
#[derive(Debug, Deserialize)]
pub struct FileArgs {
    /// The workbook's path.
    pub path: String,
}

/// How one sample was used in a run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SampleUse {
    /// The sample.
    pub sample: u64,
    /// Its name.
    pub name: String,
    /// The plate, or the bead run for a bead sample.
    pub plate: String,
    /// The well, as A01.
    pub well: Option<String>,
    /// "used", "beads" or why not.
    pub used: String,
}

/// The reply of `qfacs.run`.
#[derive(Debug, Clone, Serialize)]
pub struct RunReply {
    /// The analysis.
    pub results: Results,
    /// What was measured.
    pub measurements: Measurements,
    /// Each sample considered and how it was used.
    pub samples: Vec<SampleUse>,
    /// Bead run → the bead sample's name.
    pub bead_samples: BTreeMap<String, String>,
    /// Why wells or beads have no value.
    pub problems: Vec<String>,
}

/// The last run, kept so that the math of a number on the screen is of that
/// number, whatever changed since.
#[derive(Debug)]
pub(crate) struct LastRun {
    /// The workspace's revision when it started.
    pub(crate) revision: u64,
    /// The setup it used.
    pub(crate) config: QfacsConfig,
    /// What it gave.
    pub(crate) reply: RunReply,
}

/// The reply of `qfacs.template`.
#[derive(Debug, Clone, Serialize)]
pub struct TemplateReply {
    /// The file written.
    pub path: String,
}

/// The reply of `qfacs.export`.
#[derive(Debug, Clone, Serialize)]
pub struct ExportReply {
    /// The file written.
    pub path: String,
    /// Fits written.
    pub fits: usize,
    /// Wells written.
    pub wells: usize,
    /// Why wells or beads have no value.
    pub problems: Vec<String>,
}

pub(crate) fn stored(open: &crate::session::Open) -> Result<Option<QfacsConfig>, AppError> {
    match open.file.get(QFACS_KIND, KEY)? {
        Some(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| {
            AppError::new(
                "damaged",
                "The workspace holds a qFACS setup that this FlowGo cannot read.",
            )
        }),
        None => Ok(None),
    }
}

/// A population of a sample: a path of names from the top (`A/B/C`), or one name that
/// only one population of the sample has.
pub(crate) fn find_population(sample: &Sampled, spec: &str) -> Result<PopulationId, AppError> {
    let spec = spec.trim();
    let Some(def) = sample.def.as_ref() else {
        return Err(AppError::not_found(format!(
            "{} has no gates.",
            sample.record.name
        )));
    };
    if spec.contains('/') {
        let mut parent = None;
        for name in spec.split('/').map(str::trim).filter(|n| !n.is_empty()) {
            let found = def
                .populations()
                .find(|(_, p)| p.parent == parent && p.name == name)
                .map(|(id, _)| id);
            match found {
                Some(id) => parent = Some(id),
                None => {
                    return Err(AppError::not_found(format!(
                        "{} has no population {spec}.",
                        sample.record.name
                    )));
                }
            }
        }
        return parent.ok_or_else(|| AppError::invalid("A population path names no population."));
    }
    let found: Vec<PopulationId> = def
        .populations()
        .filter(|(_, p)| p.name == spec)
        .map(|(id, _)| id)
        .collect();
    match found.as_slice() {
        [id] => Ok(*id),
        [] => Err(AppError::not_found(format!(
            "{} has no population named {spec}.",
            sample.record.name
        ))),
        _ => Err(AppError::invalid(format!(
            "{} has {} populations named {spec}; give its path, such as Cells/{spec}.",
            sample.record.name,
            found.len()
        ))),
    }
}

pub(crate) fn population_paths(sample: &Sampled, into: &mut BTreeSet<String>) {
    let Some(def) = sample.def.as_ref() else {
        return;
    };
    let all: Vec<_> = def.populations().collect();
    for (_, p) in &all {
        let mut names = vec![p.name.clone()];
        let mut parent = p.parent;
        let mut guard = 0;
        while let Some(id) = parent {
            let Some((_, up)) = all.iter().find(|(other, _)| *other == id) else {
                break;
            };
            names.push(up.name.clone());
            parent = up.parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        names.reverse();
        into.insert(names.join("/"));
    }
}

/// The well of a sample on a 96-well plate, as A01.
pub(crate) fn plate_well(sample: &Sampled) -> Option<String> {
    let well = sample
        .record
        .well()
        .filter(|w| well_position(w).is_some())
        .or_else(|| well_of_name(&sample.record.name))?;
    let (row, col) = well_position(well)?;
    let letter = ROWS.get(row as usize..row as usize + 1)?;
    (col < flowgo_qfacs::NCOLS).then(|| well_name(letter, col + 1))
}

/// "YYYY-MM-DD HH:MM UTC" for now.
pub(crate) fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60
    )
}

impl Session {
    fn qfacs_view(
        &self,
        config: Option<QfacsConfig>,
        mut issues: Vec<Issue>,
        step: Option<(bool, Option<String>, Option<WorkspaceState>)>,
    ) -> Result<QfacsView, AppError> {
        let stored = config.is_some();
        let config = config.unwrap_or_default().fitted();
        if stored {
            issues.extend(validate(&config.setup));
        }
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
        Ok(QfacsView {
            config,
            stored,
            issues,
            populations: populations.into_iter().collect(),
            parameters,
            done,
            label,
            state,
        })
    }

    /// The stored setup, with what the interface offers for its gates and parameter.
    pub fn qfacs_get(&self) -> Result<QfacsView, AppError> {
        let config = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            stored(open)?
        };
        self.qfacs_view(config, Vec::new(), None)
    }

    fn qfacs_store(
        &self,
        config: QfacsConfig,
        label: String,
    ) -> Result<(bool, Option<String>, Option<WorkspaceState>), AppError> {
        let config = config.fitted();
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        if stored(open)?.as_ref() == Some(&config) {
            return Ok((false, None, Some(open.state()?)));
        }
        let bytes = serde_json::to_vec(&config)?;
        let step = run(open, |file| {
            file.edit("qfacs.set", &label, |edit| {
                edit.put(QFACS_KIND, KEY, &bytes)?;
                Ok(())
            })
        })?;
        Ok((step.is_some(), step.map(|s| s.label), Some(open.state()?)))
    }

    /// Stores the setup as the interface sends it, as one step of undo.
    pub fn qfacs_set(&self, arguments: SetArgs) -> Result<QfacsView, AppError> {
        let label = arguments
            .label
            .map(|l| l.trim().chars().take(80).collect::<String>())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| "Change qFACS setup".to_owned());
        let step = self.qfacs_store(arguments.config.clone(), label)?;
        self.qfacs_view(Some(arguments.config), Vec::new(), Some(step))
    }

    /// Reads a qFACS setup workbook and stores it, keeping the samples chosen for plates
    /// and bead runs of the same names, as one step of undo.
    pub fn qfacs_import(&self, arguments: &FileArgs) -> Result<QfacsView, AppError> {
        let path = PathBuf::from(&arguments.path);
        let (setup, issues) = read_setup(&path).map_err(AppError::invalid)?;
        let previous = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            stored(open)?
        }
        .unwrap_or_default();
        let source = path
            .file_name()
            .map_or_else(|| arguments.path.clone(), |n| n.to_string_lossy().into_owned());
        let config = QfacsConfig {
            setup,
            source: source.clone(),
            ..previous
        };
        let step = self.qfacs_store(config.clone(), format!("Import qFACS setup {source}"))?;
        self.qfacs_view(Some(config.fitted()), issues, Some(step))
    }

    /// Writes a blank setup workbook to fill in and import. It needs no workspace and
    /// changes nothing in one.
    pub fn qfacs_template(&self, arguments: &FileArgs) -> Result<TemplateReply, AppError> {
        let mut path = PathBuf::from(&arguments.path);
        if path.extension().is_none() {
            path.set_extension("xlsx");
        }
        write_blank_setup(&path)
            .map_err(|e| AppError::new("io", format!("Could not write {}: {e}", path.display())))?;
        Ok(TemplateReply {
            path: path.to_string_lossy().into_owned(),
        })
    }

    /// Measures every well and bead run of the stored setup and runs the analysis. The math of
    /// its numbers can then be asked for (`math.qfacs`).
    pub fn qfacs_run(&self) -> Result<RunReply, AppError> {
        let run = self.qfacs_measure()?;
        let reply = run.reply.clone();
        *self.last_qfacs.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(run));
        Ok(reply)
    }

    /// The last run of the open workspace.
    pub(crate) fn last_qfacs(&self) -> Result<Arc<LastRun>, AppError> {
        self.last_qfacs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| AppError::invalid("Run the qFACS analysis first."))
    }

    /// The stored setup, with an entry for each of its plates and bead runs.
    pub(crate) fn qfacs_config(&self) -> Result<Option<QfacsConfig>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(stored(open)?.map(QfacsConfig::fitted))
    }

    /// The bead sample of a bead run: the one chosen, or the first that has all four bead gates.
    pub(crate) fn qfacs_bead_sample(&self, source: &BeadSource, all: &[SampleRow]) -> Option<u64> {
        source.sample.or_else(|| {
            all.iter()
                .find(|row| {
                    self.sampled(row.id)
                        .is_ok_and(|s| source.gates.iter().all(|g| find_population(&s, g).is_ok()))
                })
                .map(|row| row.id)
        })
    }

    /// The samples of a plate: those chosen, else those whose plate keyword is the plate ID,
    /// else every sample but the beads when it is the `only` plate.
    pub(crate) fn qfacs_plate_samples(
        &self,
        plate: &PlateSamples,
        only: bool,
        all: &[SampleRow],
        bead_ids: &BTreeSet<u64>,
    ) -> Vec<u64> {
        if !plate.samples.is_empty() {
            return plate.samples.clone();
        }
        let cells = || all.iter().map(|row| row.id).filter(|id| !bead_ids.contains(id));
        let by_keyword: Vec<u64> = cells()
            .filter(|id| {
                self.sampled(*id)
                    .is_ok_and(|s| s.record.plate().is_some_and(|p| p.trim() == plate.plate_id))
            })
            .collect();
        if by_keyword.is_empty() && only {
            cells().collect()
        } else {
            by_keyword
        }
    }

    /// Measures and analyzes the stored setup. What it gives is kept by the caller.
    pub(crate) fn qfacs_measure(&self) -> Result<LastRun, AppError> {
        let (config, revision) = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            (stored(open)?, open.file.revision())
        };
        let config = config
            .ok_or_else(|| {
                AppError::invalid("The workspace has no qFACS setup yet: import a setup workbook first.")
            })?
            .fitted();
        let setup = &config.setup;
        let pe = setup.experiment.pe_parameter.trim().to_owned();
        let live = setup.experiment.live_gate.trim().to_owned();
        let all = self.samples()?;
        let mut problems = Vec::new();
        let mut uses = Vec::new();
        let mut measurements = Measurements::default();
        let mut bead_samples = BTreeMap::new();

        // Beads first, so their samples are left out of the plates.
        let mut bead_ids = BTreeSet::new();
        for source in &config.beads {
            let Some(id) = self.qfacs_bead_sample(source, &all) else {
                problems.push(format!(
                    "Bead run {}: no sample has the bead gates {}.",
                    source.bead_run,
                    source.gates.join(", ")
                ));
                continue;
            };
            bead_ids.insert(id);
            let mut values = [None; 4];
            match self.sampled(id) {
                Ok(sample) => {
                    bead_samples.insert(source.bead_run.clone(), sample.record.name.clone());
                    for (k, gate) in source.gates.iter().enumerate() {
                        match self.qfacs_stat(&sample, gate, &pe, false) {
                            Ok((_, gmfi)) => values[k] = gmfi,
                            Err(e) => problems.push(format!("Bead run {}: {}", source.bead_run, e.message)),
                        }
                    }
                    uses.push(SampleUse {
                        sample: id,
                        name: sample.record.name.clone(),
                        plate: source.bead_run.clone(),
                        well: None,
                        used: "beads".into(),
                    });
                }
                Err(e) => problems.push(format!("Bead run {}: {}", source.bead_run, e.message)),
            }
            measurements.beads.insert(source.bead_run.clone(), values);
        }

        let (wells, _) = expand_wells(setup);
        for plate in &config.plates {
            let wanted: BTreeSet<&str> = wells
                .iter()
                .filter(|w| w.plate_id == plate.plate_id)
                .map(|w| w.well.as_str())
                .collect();
            let ids = self.qfacs_plate_samples(plate, config.plates.len() == 1, &all, &bead_ids);
            if ids.is_empty() {
                problems.push(format!("Plate {}: no samples are chosen for it.", plate.plate_id));
            }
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
                let well = plate_well(&sample);
                let mut used = |text: String| {
                    uses.push(SampleUse {
                        sample: id,
                        name: name.clone(),
                        plate: plate.plate_id.clone(),
                        well: well.clone(),
                        used: text,
                    });
                };
                let Some(w) = well.clone() else {
                    used("no well: neither $WELLID nor the file name names one".into());
                    continue;
                };
                if !wanted.contains(w.as_str()) {
                    used("not in the layout".into());
                    continue;
                }
                if let Some(first) = seen.get(&w) {
                    used(format!("left out: {first} is already well {w}"));
                    continue;
                }
                seen.insert(w.clone(), name.clone());
                let (count, gmfi) = match self.qfacs_stat(&sample, &live, &pe, true) {
                    Ok(v) => {
                        used("used".into());
                        v
                    }
                    Err(e) => {
                        problems.push(format!("{} {w}: {}", plate.plate_id, e.message));
                        used(e.message);
                        (None, None)
                    }
                };
                measurements.wells.push(WellStat {
                    plate_id: plate.plate_id.clone(),
                    well: w,
                    sample: name.clone(),
                    count,
                    gmfi,
                });
            }
        }
        let results = analyze(setup, &measurements);
        let reply = RunReply {
            results,
            measurements,
            samples: uses,
            bead_samples,
            problems,
        };
        Ok(LastRun {
            revision,
            config,
            reply,
        })
    }

    /// The event count (when asked) and PE geometric mean of a population.
    pub(crate) fn qfacs_stat(
        &self,
        sample: &Sampled,
        population: &str,
        parameter: &str,
        count: bool,
    ) -> Result<(Option<f64>, Option<f64>), AppError> {
        if population.is_empty() {
            return Err(AppError::invalid("The setup names no gate."));
        }
        let id = find_population(sample, population)?;
        let position = sample.position(parameter).ok_or_else(|| {
            AppError::not_found(format!(
                "{} has no parameter named {parameter}.",
                sample.record.name
            ))
        })?;
        let mut requests = vec![StatSpec {
            population: Some(id.0),
            stat: "geometric_mean".into(),
            parameter: Some(position),
            percentile: None,
            of: None,
        }];
        if count {
            requests.push(StatSpec {
                population: Some(id.0),
                stat: "count".into(),
                parameter: None,
                percentile: None,
                of: None,
            });
        }
        let reply = self.statistics(&StatArgs {
            sample: sample.id,
            off_scale: false,
            requests,
        })?;
        let gmfi = reply.values.first().copied().flatten();
        let events = reply.values.get(1).copied().flatten();
        Ok((events, gmfi))
    }

    /// Runs the analysis and writes the results workbook.
    pub fn qfacs_export(&self, arguments: &FileArgs) -> Result<ExportReply, AppError> {
        self.qfacs_write(&self.qfacs_measure()?, arguments)
    }

    /// Writes the results workbook of a run.
    pub(crate) fn qfacs_write(&self, run: &LastRun, arguments: &FileArgs) -> Result<ExportReply, AppError> {
        let LastRun { config, reply, .. } = run;
        let workspace = self.state()?.name.unwrap_or_default();
        let files = self
            .samples()?
            .into_iter()
            .map(|row| {
                let file = Path::new(&row.path)
                    .file_name()
                    .map_or_else(|| row.path.clone(), |n| n.to_string_lossy().into_owned());
                (row.name, file)
            })
            .collect();
        let info = ReportInfo {
            program: format!("FlowGo {}", self.config.version),
            created: utc_now(),
            source: if config.source.is_empty() {
                workspace
            } else {
                format!("{} (workspace {workspace})", config.source)
            },
            bead_samples: reply.bead_samples.clone(),
            files,
            samples: reply
                .samples
                .iter()
                .map(|u| {
                    [
                        u.name.clone(),
                        u.plate.clone(),
                        u.well.clone().unwrap_or_default(),
                        u.used.clone(),
                    ]
                })
                .collect(),
        };
        let mut path = PathBuf::from(&arguments.path);
        if path.extension().is_none() {
            path.set_extension("xlsx");
        }
        write_results(&config.setup, &reply.results, &info, &path)
            .map_err(|e| AppError::new("io", format!("Could not write {}: {e}", path.display())))?;
        Ok(ExportReply {
            path: path.to_string_lossy().into_owned(),
            fits: reply.results.fits.len(),
            wells: reply.results.wells.len(),
            problems: reply.problems.clone(),
        })
    }
}
