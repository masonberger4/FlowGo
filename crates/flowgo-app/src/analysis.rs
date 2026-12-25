//! Gates, axis scales, plots and statistics of the open workspace.
//!
//! Every edit here is a command of `flowgo-analysis` run on the workspace
//! file, so it is on disk when the call returns and undo takes it back. The
//! workspace's lock is held while a command runs and while a sample is
//! looked up, and never while events are read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, OnceLock, PoisonError};

use flowgo_analysis::{
    AddChain, AddPopulation, Batch, CacheSource, CopyTree, Held, NamedRule, RemovePopulation,
    RenamePopulation, Resolved, SetRule, SetScale, TreeDef, Unresolved, created_populations, gate_parameters,
};
use flowgo_cache::{SourceId, ValueType};
use flowgo_comp::Unmixer;
use flowgo_fcs::FcsFile;
use flowgo_fcs::scale::flowjo_rescale;
use flowgo_gate::{
    EventSource, Gate, Interval, ParameterId, PopulationId, Rule, Scale, Scales, StatRequest, StatWork,
};
use flowgo_journal::{Command, Step};
use serde::{Deserialize, Serialize};

use crate::auto::ParameterRow;
use crate::auto_record::{AddAuto, AutoRecord, is_auto};
use crate::derived::{self, SampleDerived};
use crate::embed::{self, OutputRecord, SampleEmbedding};
use crate::error::AppError;
use crate::fit::{self, FitKind};
use crate::gate_copies::{CopyGatesTo, Via, is_copy};
use crate::gating::{
    GateReport, GateSpec, PopulationRow, ScaleRow, ScaleSpec, StatSpec, TreeReply, reshaped, rule_kind,
    rule_operands,
};
use crate::groups::sync_commands;
use crate::off_scale_results::OffScaleShare;
use crate::plot::{self, Axis, Counts, Frame, Placer};
use crate::sample::{PanelRecord, SampleRecord};
use crate::session::{Open, Session, run};
use crate::tables::Shares;

/// Bins along each axis of a two-parameter plot, unless the interface asks
/// for another number.
const GRID_BINS: u32 = 512;

/// Bins of a histogram, unless the interface asks for another number.
const HISTOGRAM_BINS: u32 = 256;

/// The arguments of `gates.add`.
#[derive(Debug, Deserialize)]
pub struct AddGate {
    /// The sample.
    pub sample: u64,
    /// The new population's name. Quadrants name themselves.
    #[serde(default)]
    pub name: Option<String>,
    /// The population the gate is drawn on, or nothing for all events.
    #[serde(default)]
    pub parent: Option<u64>,
    /// The outline.
    pub gate: GateSpec,
    /// The point the outline was asked for with `gates.auto.preview`, when
    /// it is that outline. It is kept with the gate, to say how it was made.
    #[serde(default)]
    pub auto: Option<[f64; 2]>,
}

/// One changed outline of `gates.edit`.
#[derive(Debug, Deserialize)]
pub struct GateEdit {
    /// The population.
    pub id: u64,
    /// Its new outline.
    pub gate: GateSpec,
}

/// The arguments of `gates.edit`.
#[derive(Debug, Deserialize)]
pub struct EditGates {
    /// The sample.
    pub sample: u64,
    /// The changed outlines. Several are one step of undo, as when the
    /// split point of four quadrants moves.
    pub edits: Vec<GateEdit>,
    /// True for one of many small changes in a row, such as the presses of
    /// an arrow key, which are then one step of undo together.
    #[serde(default)]
    pub nudge: bool,
}

/// The arguments of `gates.rename`.
#[derive(Debug, Deserialize)]
pub struct RenameGate {
    /// The sample.
    pub sample: u64,
    /// The population.
    pub id: u64,
    /// Its new name.
    pub name: String,
}

/// The arguments of `gates.remove`.
#[derive(Debug, Deserialize)]
pub struct RemoveGates {
    /// The sample.
    pub sample: u64,
    /// The populations. Each goes with everything gated from it.
    pub ids: Vec<u64>,
}

/// The arguments of `gates.copy`.
#[derive(Debug, Deserialize)]
pub struct CopyGates {
    /// The sample whose gates are copied.
    pub from: u64,
    /// The samples to copy them to, or nothing for every other sample.
    #[serde(default)]
    pub to: Option<Vec<u64>>,
    /// False to add the copies next to the gates a sample already has. By
    /// default they replace them.
    #[serde(default)]
    pub keep: bool,
}

/// The arguments of `scales.set`.
#[derive(Debug, Deserialize)]
pub struct SetAxisScale {
    /// The sample.
    pub sample: u64,
    /// The parameter's position in the sample.
    pub parameter: usize,
    /// The scale, or nothing to go back to FlowGo's default.
    #[serde(default)]
    pub scale: Option<ScaleSpec>,
    /// True for one of many small changes in a row.
    #[serde(default)]
    pub nudge: bool,
    /// True to set the scale on every sample that has a parameter of this
    /// name.
    #[serde(default)]
    pub all: bool,
}

/// The arguments of `plot.frame`.
#[derive(Debug, Deserialize)]
pub struct PlotArgs {
    /// The sample.
    pub sample: u64,
    /// The parameter on the x axis.
    pub x: usize,
    /// The parameter on the y axis, or nothing for a histogram of `x`.
    #[serde(default)]
    pub y: Option<usize>,
    /// The population to show, or nothing for all events.
    #[serde(default)]
    pub population: Option<u64>,
    /// Bins along each axis.
    #[serde(default)]
    pub bins: Option<u32>,
    /// Another sample whose events to count in place of the sample's own.
    /// The parameters are found in it by name. The scales, the population
    /// and the gates stay those of `sample`.
    #[serde(default)]
    pub control: Option<u64>,
}

/// The arguments of `stats.compute`.
#[derive(Debug, Deserialize)]
pub struct StatArgs {
    /// The sample.
    pub sample: u64,
    /// The statistics.
    pub requests: Vec<StatSpec>,
    /// Whether to say how far each rests on cells off the instrument's
    /// scale, which reads more of the file.
    #[serde(default)]
    pub off_scale: bool,
}

/// The reply of `stats.compute`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatReply {
    /// The value of each request, in order. Nothing where a statistic has
    /// no value, such as the median of no events.
    pub values: Vec<Option<f64>>,
    /// How far each value rests on cells off the instrument's scale, when
    /// that was asked for and one of them does.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub off_scale: Vec<Option<OffScaleShare>>,
}

/// The counts of one plot and its axes.
pub(crate) struct Counted {
    /// The x axis.
    pub(crate) x: Axis,
    /// The y axis of a grid. A histogram has none.
    pub(crate) y: Option<Axis>,
    /// The bins along each axis.
    pub(crate) bins: u32,
    /// The counts.
    pub(crate) counts: Counts,
    /// The sample's events.
    pub(crate) events: u64,
}

impl Counted {
    /// The counts as a frame of a plot of `sample`.
    fn frame(self, sample: &Sampled, population: Option<u64>) -> Result<Frame, AppError> {
        let Counted {
            x: x_axis,
            y,
            bins,
            counts,
            events,
        } = self;
        let mut header = serde_json::json!({
            "sample": sample.id,
            "population": population,
            "revision": sample.revision,
            "events": events,
        });
        match &y {
            Some(y_axis) => {
                header["kind"] = "grid".into();
                header["bins"] = serde_json::json!([bins, bins]);
                header["y"] = serde_json::to_value(y_axis)?;
            }
            None => {
                header["kind"] = "histogram".into();
                header["bins"] = serde_json::json!([bins]);
            }
        }
        header["x"] = serde_json::to_value(&x_axis)?;
        header["shown"] = counts.shown.into();
        header["peak"] = counts.peak().into();
        Ok(Frame {
            header,
            data: counts.to_bytes(),
        })
    }
}

/// What the engine needs of one sample to gate and plot it, copied out of
/// the workspace so that the lock can be let go.
pub(crate) struct Sampled {
    pub(crate) id: u64,
    /// The sample's key in the stored model: its id as text.
    pub(crate) key: String,
    pub(crate) record: SampleRecord,
    panel: Arc<PanelRecord>,
    /// The parameter names, by position: the file's own, then the results
    /// of the sample's matrix.
    pub(crate) names: Vec<String>,
    /// The sample's matrix, ready to apply, when it has one that fits it.
    pub(crate) unmixer: Option<Unmixer>,
    /// The workspace's derived parameters this sample has, in the order
    /// of their names after the results of the matrix.
    formulas: Vec<SampleDerived>,
    /// The sample's t-SNE, UMAP and FlowSOM runs, whose results follow the
    /// derived parameters.
    pub(crate) embeddings: Vec<SampleEmbedding>,
    /// What stands behind each result of the matrix, in the order of the
    /// names that follow the file's own.
    derived: Vec<Derived>,
    /// Why the sample's matrix cannot be applied to it, when it cannot.
    matrix_problem: Option<String>,
    /// The name of the sample's matrix.
    matrix_name: Option<String>,
    /// The parameters that gates of the sample are on and the sample lacks,
    /// with the name of a matrix that would give them.
    elsewhere: BTreeMap<String, String>,
    /// The cytometer's FlowJo rescale.
    pub(crate) rescale: f64,
    /// The files of the first samples of the plate with the same
    /// parameters, whose events set the default scatter axes of all of it.
    mates: Vec<String>,
    /// The files of samples from all over the plate with the same
    /// parameters, whose events set the default axes of its unmixed dyes.
    /// Empty when the sample's matrix is not a spectral one.
    spread: Vec<String>,
    /// The default scales of the results of its matrix, once asked for: a
    /// page asks for them at every layer.
    unmixed: OnceLock<Arc<[ScaleSpec]>>,
    revision: u64,
    /// The stored populations and scales, when the sample has any.
    pub(crate) def: Option<TreeDef>,
    /// The stored tree on this sample's parameter positions.
    pub(crate) resolved: Resolved,
}

/// A compensated or unmixed parameter: a result of the sample's matrix.
struct Derived {
    /// What it measures, such as "PE": the matrix's own label for the
    /// result, or else the label of the detector it is named after.
    label: Option<String>,
    /// The range of the detector it is named after, for its default scale.
    range: f64,
}

impl Sampled {
    pub(crate) fn of(open: &Open, sample: u64) -> Result<Sampled, AppError> {
        Sampled::under(open, sample, open.model.matrix_of(&sample.to_string()))
    }

    /// The sample as it is with this matrix in place of its own.
    pub(crate) fn under(
        open: &Open,
        sample: u64,
        matrix: Option<flowgo_analysis::MatrixId>,
    ) -> Result<Sampled, AppError> {
        let record = open
            .samples
            .get(&sample)
            .cloned()
            .ok_or_else(|| AppError::not_found(format!("The workspace has no sample {sample}.")))?;
        let panel = open
            .panels
            .get(&record.panel)
            .cloned()
            .ok_or_else(|| AppError::not_found("The sample's parameter list is missing."))?;
        let mut names: Vec<String> = panel.parameters.iter().map(|p| p.name.clone()).collect();
        let key = sample.to_string();
        let rescale = record.cytometer().map_or(1.0, flowjo_rescale);

        // The results of the sample's matrix follow the file's parameters,
        // as `CacheSource::for_sample` numbers them. A matrix that does not
        // fit the sample adds none, and a gate on one of its results then
        // says why it has no count.
        let (mut unmixer, mut derived, mut matrix_problem) = (None, Vec::new(), None);
        let (mut spectral, mut matrix_name) = (false, None);
        if let Some(matrix) = matrix.and_then(|id| open.model.matrix(id)) {
            matrix_name = Some(matrix.name.clone());
            let own: Vec<&str> = names.iter().map(String::as_str).collect();
            match Unmixer::new(matrix, &own) {
                Ok(ready) => {
                    for name in ready.output_names() {
                        let output = (0..matrix.outputs().len())
                            .find(|at| matrix.output_name(*at).as_deref() == Some(name.as_str()))
                            .and_then(|at| matrix.outputs().get(at));
                        let detector = output
                            .and_then(|output| panel.parameters.iter().find(|p| p.name == output.detector));
                        derived.push(Derived {
                            label: output
                                .and_then(|output| output.label.clone())
                                .or_else(|| detector.and_then(|d| d.label.clone())),
                            range: detector.map_or(f64::NAN, |d| d.range),
                        });
                    }
                    names.extend(ready.output_names().iter().cloned());
                    unmixer = Some(ready);
                    spectral = matrix.spectral;
                }
                Err(error) => matrix_problem = Some(error.to_string()),
            }
        }
        let mates = open
            .plate_of(&record)
            .take(fit::MATES)
            .map(|other| other.path.clone())
            .collect();
        let spread = if spectral {
            let plate: Vec<&SampleRecord> = open.plate_of(&record).collect();
            fit::spread(plate.len())
                .into_iter()
                .map(|at| plate[at].path.clone())
                .collect()
        } else {
            Vec::new()
        };
        // Derived parameters come last, so that a formula can use the
        // results of the matrix.
        let matrix_end = names.len();
        let formulas = derived::for_sample(&derived::stored(open)?, &mut names);
        debug_assert_eq!(names.len(), matrix_end + formulas.len());
        // Results of t-SNE, UMAP and FlowSOM runs come after them all.
        let embeddings = embed::for_sample(&embed::stored(open)?, sample, &mut names);
        let resolved = open.model.resolve(&key, &names);
        let mut elsewhere = BTreeMap::new();
        for why in resolved.unresolved.values() {
            if let Unresolved::MissingParameter(name) = why
                && let Some((_, matrix)) = open
                    .model
                    .matrices()
                    .find(|(_, matrix)| matrix.output_names().contains(name))
            {
                elsewhere.insert(name.clone(), matrix.name.clone());
            }
        }
        Ok(Sampled {
            id: sample,
            def: open.model.tree(&key).cloned(),
            resolved,
            revision: open.file.revision(),
            key,
            record,
            panel,
            names,
            unmixer,
            formulas,
            embeddings,
            derived,
            matrix_problem,
            matrix_name,
            elsewhere,
            rescale,
            mates,
            spread,
            unmixed: OnceLock::new(),
        })
    }

    /// This sample's events under the gates and scales of `other`, to lie
    /// behind a plot of `other`. What is stored for this sample itself is
    /// left out.
    fn gated_as(mut self, other: &Sampled) -> Sampled {
        // The evaluation is kept apart from the sample's own, so that the
        // two do not take turns replacing each other.
        self.key = format!("{}|control", self.key);
        self.resolved = other
            .def
            .as_ref()
            .map(|def| def.resolve(&self.names))
            .unwrap_or_default();
        self.def = other.def.clone();
        self
    }

    /// The label and the range of the parameter at `position`, which must
    /// be one of the sample's: a parameter of the file, or a result of the
    /// sample's matrix.
    /// How many of the parameters are the file's own. The rest are results
    /// of the sample's matrix.
    pub(crate) fn file_parameters(&self) -> usize {
        self.panel.parameters.len()
    }

    /// Where the results of the sample's matrix end and its derived
    /// parameters begin.
    pub(crate) fn matrix_end(&self) -> usize {
        self.panel.parameters.len() + self.derived.len()
    }

    /// The parameters FlowGo works out event by event with math to show:
    /// the results of the sample's matrix, then its derived parameters.
    pub(crate) fn calculated(&self) -> std::ops::Range<usize> {
        self.file_parameters()..self.matrix_end() + self.formulas.len()
    }

    /// The derived parameter at `position`, when it is one.
    pub(crate) fn formula_at(&self, position: usize) -> Option<&SampleDerived> {
        position
            .checked_sub(self.matrix_end())
            .and_then(|at| self.formulas.get(at))
    }

    /// The output of a t-SNE, UMAP or FlowSOM run at `position`, when it
    /// is one.
    fn output_at(&self, position: usize) -> Option<&OutputRecord> {
        self.embeddings
            .iter()
            .find(|e| e.outputs().contains(&position))
            .and_then(|e| e.record.outputs.get(position - e.start))
    }

    pub(crate) fn described(&self, position: usize) -> (Option<&str>, f64) {
        match self.panel.parameters.get(position) {
            Some(parameter) => (parameter.label.as_deref(), parameter.range),
            None => match self.derived.get(position - self.panel.parameters.len()) {
                Some(derived) => (derived.label.as_deref(), derived.range),
                None => match self.formula_at(position) {
                    Some(formula) => (None, formula.max),
                    None => (None, self.output_at(position).map_or(f64::NAN, |o| o.max)),
                },
            },
        }
    }

    pub(crate) fn check(&self, position: usize) -> Result<(), AppError> {
        if position < self.names.len() {
            Ok(())
        } else {
            Err(AppError::invalid(format!(
                "{} has no parameter {}.",
                self.record.name,
                position + 1
            )))
        }
    }

    /// The first position of the parameter of this name.
    pub(crate) fn position(&self, name: &str) -> Option<ParameterId> {
        self.names.iter().position(|other| other == name)
    }

    /// FlowGo's default scale for the parameter at `position`, from what
    /// the file says of it. [`Session::default_spec`] fits it to the events
    /// where that says too little.
    fn declared_spec(&self, position: usize) -> ScaleSpec {
        // A derived parameter is shown on the linear range it was given.
        if let Some(formula) = self.formula_at(position) {
            return ScaleSpec::Linear {
                min: formula.min,
                max: formula.max,
            };
        }
        if let Some(output) = self.output_at(position) {
            return ScaleSpec::Linear {
                min: output.min,
                max: output.max,
            };
        }
        // A result of the matrix is shown like the detector it is named
        // after: "Comp-B5 (575)-A" like "B5 (575)-A".
        let (_, range) = self.described(position);
        ScaleSpec::default_for(
            &self.names[position],
            range / self.rescale,
            self.record.cytometer(),
        )
    }

    /// What a parameter is called on an axis: its label, or else its name.
    fn title(&self, position: usize) -> &str {
        self.described(position).0.unwrap_or(&self.names[position])
    }

    /// True when a stored gate of the sample is on the parameter `name`.
    fn gated_on(&self, name: &str) -> bool {
        self.def.as_ref().is_some_and(|def| {
            def.populations()
                .any(|(_, stored)| stored.rule.parameters().iter().any(|p| p == name))
        })
    }

    /// Refuses a population the sample's tree cannot evaluate, naming the
    /// gate and what it lacks. The engine itself only knows that the
    /// population is not among those it was given.
    pub(crate) fn shown(&self, population: Option<u64>) -> Result<(), AppError> {
        match population {
            Some(id) if self.resolved.tree.get(PopulationId(id)).is_none() => Err(self.not_shown(id)),
            _ => Ok(()),
        }
    }

    /// The error for a population of the sample that has no events to show.
    pub(crate) fn not_shown(&self, id: u64) -> AppError {
        let id = PopulationId(id);
        let why = self.resolved.unresolved.get(&id).map_or_else(
            || "It is not in the sample's gating tree.".to_owned(),
            |why| self.explain(why),
        );
        let name = match self.def.as_ref().and_then(|def| def.population(id)) {
            Some(stored) => stored.name.as_str(),
            None => "That population",
        };
        AppError::not_found(format!("{name} cannot be shown on {}. {why}", self.record.name))
    }

    /// Why a population cannot be evaluated. For one that depends on
    /// another, this follows the tree up to the gate that is the cause.
    pub(crate) fn explain(&self, why: &Unresolved) -> String {
        let Unresolved::DependsOn(first) = why else {
            return self.explain_own(why);
        };
        let mut cause = *first;
        let mut seen = BTreeSet::from([cause]);
        while let Some(Unresolved::DependsOn(next)) = self.resolved.unresolved.get(&cause) {
            // Populations that wait on each other have no first cause.
            if !seen.insert(*next) {
                break;
            }
            cause = *next;
        }
        let name = self
            .def
            .as_ref()
            .and_then(|def| def.population(cause))
            .map_or_else(|| format!("population {}", cause.0), |stored| stored.name.clone());
        match self.resolved.unresolved.get(&cause) {
            Some(Unresolved::MissingParameter(parameter)) => format!(
                "It depends on the gate {name}, which is on {parameter}. {}",
                self.explain_own(&Unresolved::MissingParameter(parameter.clone()))
            ),
            Some(own) if !matches!(own, Unresolved::DependsOn(_)) => format!(
                "It depends on {name}, which cannot be evaluated. {name}: {}",
                self.explain_own(own)
            ),
            _ => format!("It depends on {name}, which cannot be evaluated."),
        }
    }

    /// Why a population cannot be evaluated, for a cause of its own.
    fn explain_own(&self, why: &Unresolved) -> String {
        match why {
            Unresolved::MissingParameter(name) => {
                let mut text = format!("This sample has no parameter named {name}.");
                if let Some(problem) = &self.matrix_problem {
                    // Most likely a result of the matrix, which is not there.
                    text.push_str(&format!(" Its matrix cannot be applied: {problem}."));
                } else if let Some(other) = self.elsewhere.get(name) {
                    text.push_str(&match &self.matrix_name {
                        Some(own) if own == other => {
                            format!(" It is a result of another matrix that is also named {other}.")
                        }
                        Some(own) => {
                            format!(" It is a result of the matrix {other}, and this sample uses {own}.")
                        }
                        None => {
                            format!(" It is a result of the matrix {other}, and this sample has no matrix.")
                        }
                    });
                }
                text
            }
            Unresolved::MissingScale(name) => format!("The parameter {name} has no axis scale."),
            Unresolved::MissingPopulation(_) => "It names a population that is no longer there.".to_owned(),
            Unresolved::Refused(reason) => format!("The gate cannot be used: {reason}."),
            _ => "It cannot be evaluated on this sample.".to_owned(),
        }
    }
}

fn percent(count: Option<u64>, of: Option<u64>) -> Option<f64> {
    match (count, of) {
        (Some(count), Some(of)) if of > 0 => Some(count as f64 / of as f64 * 100.0),
        _ => None,
    }
}

pub(crate) fn gate_report(open: &Open, step: Option<Step>) -> Result<GateReport, AppError> {
    let ids = step
        .as_ref()
        .map(|step| {
            created_populations(step)
                .into_iter()
                .map(|(_, id)| id.0)
                .collect()
        })
        .unwrap_or_default();
    Ok(GateReport {
        done: step.is_some(),
        label: step.map(|s| s.label),
        ids,
        state: open.state()?,
    })
}

/// Runs the commands as one step under `label`. Without a label a single
/// command keeps its own.
pub(crate) fn execute(
    open: &mut Open,
    mut commands: Vec<Box<dyn Command + Send>>,
    label: String,
    merge_key: Option<String>,
) -> Result<GateReport, AppError> {
    let step = match commands.len() {
        0 => None,
        1 if label.is_empty() => {
            let command = commands.remove(0);
            run(open, |file| file.execute(&*command))?
        }
        _ => {
            let batch = Batch {
                label,
                merge_key,
                commands,
            };
            run(open, |file| file.execute(&batch))?
        }
    };
    gate_report(open, step)
}

impl Session {
    pub(crate) fn sampled(&self, sample: u64) -> Result<Sampled, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        open.check_meant()?;
        Sampled::of(open, sample)
    }

    /// The scale with these settings, from the ones built before when it
    /// is among them.
    fn built(&self, spec: ScaleSpec) -> Result<Scale, AppError> {
        let key = format!("{spec:?}");
        let mut built = self.default_scales.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(scale) = built.get(&key) {
            return Ok(scale.clone());
        }
        let scale = spec.scale()?;
        built.insert(key, scale.clone());
        Ok(scale)
    }

    /// FlowGo's default scale for the parameter at `position` of a sample.
    ///
    /// A scatter parameter whose range is far beyond any event, as on the
    /// A8, gets a linear axis fitted to the events. The first samples of
    /// the plate set it for every sample of the plate, so that they can be
    /// compared, and samples added later do not move it. When no file can
    /// be read the axis is the parameter's own range.
    ///
    /// An unmixed dye gets the axis of the detector it is named after, with
    /// a part around zero that is wide enough for the plate's cells.
    fn default_spec(&self, sample: &Sampled, position: usize) -> ScaleSpec {
        if !sample.spread.is_empty() && (sample.file_parameters()..sample.matrix_end()).contains(&position) {
            return self.unmixed_specs(sample)[position - sample.file_parameters()];
        }
        let declared = sample.declared_spec(position);
        if position >= sample.file_parameters() || !declared.is_beyond_events(&sample.names[position]) {
            return declared;
        }
        let key = (sample.mates.clone(), position);
        // Held while the files are read, so that the parameter list and the
        // plot, which ask at the same time, read them once.
        let mut fitted = self.fitted_scales.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(spec) = fitted.get(&key) {
            return *spec;
        }
        let read = |path: &str| {
            self.file_values(sample, Path::new(path), position)
                .unwrap_or_default()
        };
        let mut values: Vec<f64> = sample.mates.iter().flat_map(|path| read(path)).collect();
        if values.is_empty() && !sample.mates.contains(&sample.record.path) {
            values = read(&sample.record.path);
        }
        match fit::fit(FitKind::Linear, values) {
            Ok(spec) => {
                fitted.insert(key, spec);
                spec
            }
            Err(_) => declared,
        }
    }

    /// The default scales of the results of a sample's spectral matrix, in
    /// their order: fitted together, since a file is unmixed into all of
    /// them at once.
    fn unmixed_specs(&self, sample: &Sampled) -> Arc<[ScaleSpec]> {
        if let Some(specs) = sample.unmixed.get() {
            return specs.clone();
        }
        let own = sample.file_parameters();
        let positions: Vec<usize> = (own..sample.matrix_end()).collect();
        let declared: Vec<ScaleSpec> = positions.iter().map(|at| sample.declared_spec(*at)).collect();
        let Some(unmixer) = &sample.unmixer else {
            return declared.into();
        };
        // Another matrix gives the same events other amounts.
        let matrix: Vec<_> = (0..positions.len())
            .map(|output| unmixer.column_key(output, ValueType::F32))
            .collect();
        let key = (sample.spread.clone(), format!("{matrix:?}"));
        let mut fitted = self.unmixed_scales.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(specs) = fitted.get(&key) {
            return sample.unmixed.get_or_init(|| specs.clone()).clone();
        }
        let mut widths = vec![Vec::new(); positions.len()];
        let mut read = false;
        for path in &sample.spread {
            let Ok(Some(mut source)) = self.file_source(sample, Path::new(path), Some(unmixer), &positions)
            else {
                continue;
            };
            for (at, position) in positions.iter().enumerate() {
                if let Ok(values) = plot::values(&mut source, *position, None, fit::VALUES / fit::SPREAD) {
                    read = true;
                    widths[at].push(fit::straight_part(&declared[at], &values));
                }
            }
        }
        let specs: Arc<[ScaleSpec]> = declared
            .iter()
            .zip(&widths)
            .map(|(spec, widths)| fit::around_zero(spec, widths.iter().copied().fold(0.0, f64::max)))
            .collect();
        if read {
            fitted.insert(key, specs.clone());
        }
        specs
    }

    /// Values of the file parameter at `position` in a file that has the
    /// same parameters as `sample`.
    fn file_values(&self, sample: &Sampled, path: &Path, position: usize) -> Result<Vec<f64>, AppError> {
        match self.file_source(sample, path, None, &[position])? {
            Some(mut source) => plot::values(&mut source, position, None, fit::VALUES / fit::MATES),
            None => Ok(Vec::new()),
        }
    }

    /// The events of a file for the parameters `wanted` of `sample`, or
    /// nothing when the file has other parameters.
    fn file_source(
        &self,
        sample: &Sampled,
        path: &Path,
        unmixer: Option<&Unmixer>,
        wanted: &[usize],
    ) -> Result<Option<CacheSource>, AppError> {
        let file = FcsFile::open(path).map_err(|e| AppError::fcs(path, &e))?;
        if file.parameters().len() != sample.file_parameters() {
            return Ok(None);
        }
        let id = SourceId::of(&file)?;
        let source = CacheSource::for_sample(&self.cache()?, &file, id, unmixer, wanted, sample.rescale)?;
        Ok(Some(source))
    }

    /// The scale the parameter at `position` is shown on, and whether it is
    /// stored for the sample.
    pub(crate) fn scale_at(&self, sample: &Sampled, position: usize) -> Result<(Scale, bool), AppError> {
        sample.check(position)?;
        match sample.resolved.scales.get(position) {
            Some(scale) => Ok((scale.clone(), true)),
            None => Ok((self.built(self.default_spec(sample, position))?, false)),
        }
    }

    /// The commands that store FlowGo's default scale for each of the
    /// parameters that has no stored one. A gate counts on its axes' scales,
    /// so they are stored with the first gate drawn on them.
    pub(crate) fn store_scales(
        &self,
        sample: &Sampled,
        positions: &[usize],
        commands: &mut Vec<Box<dyn Command + Send>>,
    ) -> Result<(), AppError> {
        let mut done: Vec<usize> = Vec::new();
        for position in positions {
            sample.check(*position)?;
            if done.contains(position) || sample.position(&sample.names[*position]) != Some(*position) {
                continue;
            }
            done.push(*position);
            if sample.resolved.scales.get(*position).is_none() {
                commands.push(Box::new(SetScale {
                    tree: sample.key.clone(),
                    parameter: sample.names[*position].clone(),
                    scale: Some(self.built(self.default_spec(sample, *position))?),
                    nudge: false,
                }));
            }
        }
        Ok(())
    }

    /// The sample's events for the parameters `wanted`, through the cache.
    pub(crate) fn source(&self, sample: &Sampled, wanted: &[ParameterId]) -> Result<CacheSource, AppError> {
        let record = &sample.record;
        let path = Path::new(&record.path);
        if !path.is_file() {
            return Err(AppError::not_found(format!(
                "{} is no longer at {}.",
                record.name, record.path
            )));
        }
        let file = FcsFile::open(path).map_err(|e| AppError::fcs(path, &e))?;
        if file.parameters().len() != sample.panel.parameters.len() {
            return Err(AppError::new(
                "changed",
                format!("{} has changed since it was added to the workspace.", record.name),
            ));
        }
        // Computed from the file as it is now, so the cache can never hand
        // back the columns of an older version of the file.
        let id = SourceId::of(&file)?;
        // A derived parameter needs its inputs, which may be derived in
        // turn, but only from parameters before it: one pass from the end
        // finds them all.
        let end = sample.matrix_end();
        let mut needed: Vec<bool> = vec![false; sample.names.len()];
        for position in wanted {
            if let Some(slot) = needed.get_mut(*position) {
                *slot = true;
            }
        }
        // A run's inputs come before it, and may be results of an earlier
        // run or derived parameters: marked from the last run back, then
        // the derived parameters from the last back.
        for embedding in sample.embeddings.iter().rev() {
            if embedding.outputs().any(|p| needed[p]) {
                for input in &embedding.inputs {
                    needed[*input] = true;
                }
            }
        }
        for (at, formula) in sample.formulas.iter().enumerate().rev() {
            if needed[end + at] {
                for input in formula.formula.inputs() {
                    needed[*input] = true;
                }
            }
        }
        let base: Vec<ParameterId> = wanted
            .iter()
            .copied()
            .filter(|p| *p < end)
            .chain((0..end).filter(|p| needed[*p] && !wanted.contains(p)))
            .collect();
        let cache = self.cache()?;
        let mut source =
            CacheSource::for_sample(&cache, &file, id, sample.unmixer.as_ref(), &base, sample.rescale)?;
        for (at, formula) in sample.formulas.iter().enumerate() {
            if needed[end + at] {
                source.add_derived(&cache, end + at, &formula.formula)?;
            }
        }
        for embedding in &sample.embeddings {
            if embedding.outputs().any(|p| needed[p]) {
                self.add_embedding(&cache, &mut source, sample, embedding)?;
            }
        }
        if let Some(beyond) = wanted.iter().find(|p| **p >= sample.names.len()) {
            return Err(AppError::invalid(format!(
                "{} has no parameter {}.",
                record.name,
                beyond + 1
            )));
        }
        Ok(source)
    }

    /// The sample's gates evaluated, and its events for the gates'
    /// parameters and `extra`. After an edit only what changed is computed.
    pub(crate) fn evaluate(
        &self,
        sample: &Sampled,
        extra: &[ParameterId],
    ) -> Result<(Held, CacheSource), AppError> {
        let mut wanted = gate_parameters(&sample.resolved.tree);
        for parameter in extra {
            if !wanted.contains(parameter) {
                wanted.push(*parameter);
            }
        }
        let mut source = self.source(sample, &wanted)?;
        let (held, _) = self.evaluations.evaluate(
            &sample.key,
            &sample.resolved.tree,
            &sample.resolved.scales,
            &mut source,
        )?;
        Ok((held, source))
    }

    /// A sample's gating tree with the count of every population.
    ///
    /// A population that cannot be evaluated on this sample, such as a gate
    /// on a parameter the sample lacks, is listed without a count and with
    /// the reason. When the sample's file cannot be read, the tree is still
    /// listed, without counts, and the reply says why.
    pub fn gate_tree(&self, sample: u64) -> Result<TreeReply, AppError> {
        self.tree_of(&self.sampled(sample)?)
    }

    /// [`Session::gate_tree`] of a sample at hand.
    pub(crate) fn tree_of(&self, sample: &Sampled) -> Result<TreeReply, AppError> {
        let mut reply = TreeReply {
            sample: sample.id,
            events: sample.record.events,
            revision: sample.revision,
            problem: None,
            populations: Vec::new(),
        };
        let Some(def) = &sample.def else {
            return Ok(reply);
        };
        let evaluation = if sample.resolved.tree.is_empty() {
            None
        } else {
            match self.evaluate(sample, &[]) {
                Ok((held, _)) => Some(held),
                Err(error) => {
                    reply.problem = Some(error.message);
                    None
                }
            }
        };
        let count = |id: PopulationId| evaluation.as_ref().and_then(|held| held.count(id));
        let (mut automatic, mut copied) = (Vec::new(), Vec::new());
        {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            for (id, _) in def.populations() {
                if is_auto(&open.file, &sample.key, id)? {
                    automatic.push(id);
                }
                if is_copy(&open.file, &sample.key, id)? {
                    copied.push(id);
                }
            }
        }
        for (id, stored) in def.populations() {
            let rule = stored.rule.on(|name| sample.position(name));
            let gate = match &rule {
                Ok(Rule::Gate(gate)) => Some(gate),
                _ => None,
            };
            let parent = match stored.parent {
                Some(parent) => count(parent),
                None => evaluation.as_ref().map(|_| sample.record.events),
            };
            reply.populations.push(PopulationRow {
                id: id.0,
                name: stored.name.clone(),
                parent: stored.parent.map(|parent| parent.0),
                kind: rule_kind(stored.rule.rule()),
                gate: gate.map(|gate| GateSpec::of(&gate.shape)),
                inverted: matches!(stored.rule.rule(), Rule::Gate(gate) if gate.inverted),
                parameters: stored.rule.parameters().to_vec(),
                operands: rule_operands(stored.rule.rule()),
                count: count(id),
                of_parent: percent(count(id), parent),
                of_total: percent(count(id), Some(sample.record.events)),
                problem: sample.resolved.unresolved.get(&id).map(|why| sample.explain(why)),
                auto: automatic.contains(&id),
                copied: copied.contains(&id),
            });
        }
        Ok(reply)
    }

    /// Adds a gate to a sample as a new population, as one step of undo.
    /// A quadrant adds four.
    pub fn add_gate(&self, arguments: AddGate) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let sample = Sampled::of(open, arguments.sample)?;
        let parent = arguments.parent.map(PopulationId);
        let (x, y) = arguments.gate.parameters();
        let mut commands: Vec<Box<dyn Command + Send>> = Vec::new();
        self.store_scales(&sample, &[x, y.unwrap_or(x)], &mut commands)?;

        let mut add = |name: String, gate: Gate| -> Result<(), AppError> {
            commands.push(Box::new(AddPopulation {
                tree: sample.key.clone(),
                name,
                parent,
                rule: NamedRule::gate(gate, &sample.names)?,
            }));
            Ok(())
        };
        let label = match &arguments.gate {
            GateSpec::Quadrant { x, y, split } => {
                if !split.iter().all(|v| v.is_finite()) {
                    return Err(AppError::invalid(
                        "A quadrant's split point must be made of numbers.",
                    ));
                }
                let (across, up) = (sample.title(*x), sample.title(*y));
                // FlowJo's order and its names.
                let names = [
                    format!("Q1: {across}- , {up}+"),
                    format!("Q2: {across}+ , {up}+"),
                    format!("Q3: {across}+ , {up}-"),
                    format!("Q4: {across}- , {up}-"),
                ];
                for (name, gate) in names.into_iter().zip(Gate::quadrants(*x, *y, split[0], split[1])) {
                    add(name, gate)?;
                }
                format!("Add quadrant gates on {}", sample.record.place())
            }
            GateSpec::Bisector { x, y, split } => {
                if !split.is_finite() {
                    return Err(AppError::invalid("A bisector's split must be a number."));
                }
                let across = sample.title(*x);
                let (low, high) = (Interval::below(*split), Interval::at_least(*split));
                let halves = match y {
                    None => [Gate::range(*x, low), Gate::range(*x, high)],
                    Some(y) => [
                        Gate::rectangle(*x, *y, low, Interval::unbounded()),
                        Gate::rectangle(*x, *y, high, Interval::unbounded()),
                    ],
                };
                // The low side first, as the halves lie on the plot. A name a
                // sibling has already gets a number, as FlowJo knows a
                // population by its path of names.
                let taken: Vec<&str> = sample
                    .def
                    .as_ref()
                    .map(|def| {
                        def.populations()
                            .filter(|(_, stored)| stored.parent == parent)
                            .map(|(_, stored)| stored.name.as_str())
                            .collect()
                    })
                    .unwrap_or_default();
                let fresh = |base: String| {
                    if !taken.contains(&base.as_str()) {
                        return base;
                    }
                    (1..)
                        .map(|n| format!("{base}-{n}"))
                        .find(|name| !taken.contains(&name.as_str()))
                        .unwrap_or(base)
                };
                let names = [fresh(format!("{across}-")), fresh(format!("{across}+"))];
                for (name, gate) in names.into_iter().zip(halves) {
                    add(name, gate)?;
                }
                format!("Add bisector gates on {}", sample.record.place())
            }
            outline => {
                let name = arguments.name.as_deref().map(str::trim).unwrap_or_default();
                if name.is_empty() {
                    return Err(AppError::invalid("A gate needs a name."));
                }
                let gate = Gate::new(outline.shape()?);
                let on = (sample.names.get(x), y.and_then(|y| sample.names.get(y)));
                let record = match (arguments.auto, on) {
                    (Some(point), (Some(x), Some(y))) => AutoRecord::drawn(point, (x, y), &gate),
                    _ => None,
                };
                match record {
                    Some(record) => commands.push(Box::new(AddAuto {
                        chain: AddChain {
                            tree: sample.key.clone(),
                            parent,
                            populations: vec![(name.to_owned(), NamedRule::gate(gate, &sample.names)?)],
                        },
                        records: vec![Some(record)],
                    })),
                    None => add(name.to_owned(), gate)?,
                }
                format!("Add gate {name} on {}", sample.record.place())
            }
        };
        commands.extend(sync_commands(open, arguments.sample)?);
        execute(open, commands, label, None)
    }

    /// Changes the outlines of gates of a sample, as one step of undo. A
    /// gate keeps its grid and whether it is inverted.
    pub fn edit_gates(&self, arguments: EditGates) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let sample = Sampled::of(open, arguments.sample)?;
        let mut scales: Vec<Box<dyn Command + Send>> = Vec::new();
        let mut rules: Vec<Box<dyn Command + Send>> = Vec::new();
        let mut ids = Vec::new();
        let mut names = Vec::new();
        let mut positions = Vec::new();
        for edit in &arguments.edits {
            let id = PopulationId(edit.id);
            let stored = sample
                .def
                .as_ref()
                .and_then(|def| def.population(id))
                .ok_or_else(|| {
                    AppError::not_found(format!("{} has no population {}.", sample.record.name, edit.id))
                })?;
            let (x, y) = edit.gate.parameters();
            names.push(stored.name.clone());
            positions.extend([x, y.unwrap_or(x)]);
            let gate = reshaped(stored.rule.rule(), edit.gate.shape()?)?;
            rules.push(Box::new(SetRule {
                tree: sample.key.clone(),
                id,
                rule: NamedRule::gate(gate, &sample.names)?,
                // A batch merges as a whole, by its own key.
                nudge: arguments.nudge && arguments.edits.len() == 1,
            }));
            ids.push(edit.id);
        }
        self.store_scales(&sample, &positions, &mut scales)?;
        scales.append(&mut rules);
        scales.extend(sync_commands(open, arguments.sample)?);
        let place = sample.record.place();
        let label = match names.as_slice() {
            [name] => format!("Change gate {name} on {place}"),
            names => format!("Change {} gates on {place}", names.len()),
        };
        let merge_key = arguments
            .nudge
            .then(|| format!("gates.edit|{}|{ids:?}", sample.key));
        execute(open, scales, label, merge_key)
    }

    /// Renames a population.
    pub fn rename_gate(&self, arguments: RenameGate) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let name = arguments.name.trim();
        if name.is_empty() {
            return Err(AppError::invalid("A gate needs a name."));
        }
        let command = RenamePopulation {
            tree: arguments.sample.to_string(),
            id: PopulationId(arguments.id),
            name: name.to_owned(),
        };
        // The gate's old name and its sample, when both are still there.
        let label = match Sampled::of(open, arguments.sample) {
            Ok(sample) => {
                let old = sample
                    .def
                    .as_ref()
                    .and_then(|def| def.population(PopulationId(arguments.id)))
                    .map(|stored| stored.name.clone());
                match old {
                    Some(old) => format!("Rename gate {old} to {name} on {}", sample.record.place()),
                    None => format!("Rename gate to {name} on {}", sample.record.place()),
                }
            }
            Err(_) => format!("Rename gate to {name}"),
        };
        let mut commands: Vec<Box<dyn Command + Send>> = vec![Box::new(command)];
        commands.extend(sync_commands(open, arguments.sample)?);
        execute(open, commands, label, None)
    }

    /// Removes populations of a sample, each with everything gated from
    /// it, as one step of undo. Ids the sample does not have are ignored.
    pub fn remove_gates(&self, arguments: RemoveGates) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let sample = Sampled::of(open, arguments.sample)?;
        let Some(def) = &sample.def else {
            return gate_report(open, None);
        };
        let mut ids: Vec<u64> = arguments
            .ids
            .iter()
            .copied()
            .filter(|id| def.population(PopulationId(*id)).is_some())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        // A population below another one in the list goes with it.
        let under_another = |id: u64| {
            let mut above = def.population(PopulationId(id)).and_then(|stored| stored.parent);
            let mut steps = 0;
            while let Some(parent) = above {
                if ids.contains(&parent.0) {
                    return true;
                }
                steps += 1;
                if steps > 10_000 {
                    break;
                }
                above = def.population(parent).and_then(|stored| stored.parent);
            }
            false
        };
        let commands: Vec<Box<dyn Command + Send>> = ids
            .iter()
            .filter(|id| !under_another(**id))
            .map(|id| {
                Box::new(RemovePopulation {
                    tree: sample.key.clone(),
                    id: PopulationId(*id),
                }) as Box<dyn Command + Send>
            })
            .collect();
        let place = sample.record.place();
        let removed: Vec<u64> = ids.iter().copied().filter(|id| !under_another(*id)).collect();
        let label = match removed.as_slice() {
            [id] => {
                let name = def
                    .population(PopulationId(*id))
                    .map(|stored| stored.name.clone())
                    .unwrap_or_default();
                format!("Remove gate {name} on {place}")
            }
            removed => format!("Remove {} gates on {place}", removed.len()),
        };
        let mut commands = commands;
        if !commands.is_empty() {
            commands.extend(sync_commands(open, arguments.sample)?);
        }
        execute(open, commands, label, None)
    }

    /// Copies a sample's gates and scales to other samples, as one step of
    /// undo.
    pub fn copy_gates(&self, arguments: CopyGates) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        if !open.samples.contains_key(&arguments.from) {
            return Err(AppError::not_found(format!(
                "The workspace has no sample {}.",
                arguments.from
            )));
        }
        let to: Vec<String> = match arguments.to {
            Some(ids) => ids
                .iter()
                .filter(|id| open.samples.contains_key(id))
                .map(u64::to_string)
                .collect(),
            None => open.samples.keys().map(u64::to_string).collect(),
        };
        let others = to.iter().filter(|id| **id != arguments.from.to_string()).count();
        let label = format!(
            "Copy the gates of {} to {}",
            open.samples
                .get(&arguments.from)
                .map(SampleRecord::place)
                .unwrap_or_default(),
            if others == 1 {
                "1 sample".to_owned()
            } else {
                format!("{others} samples")
            }
        );
        let command = CopyGatesTo {
            copy: CopyTree {
                from: arguments.from.to_string(),
                to,
                replace: !arguments.keep,
                scales: true,
            },
            via: Via::Applied,
        };
        execute(open, vec![Box::new(command)], label, None)
    }

    /// Every parameter of a sample with the scale it is shown on: the
    /// file's own, then the compensated or unmixed ones of the sample's
    /// matrix, when it has one.
    pub fn scales(&self, sample: u64) -> Result<Vec<ScaleRow>, AppError> {
        let sample = self.sampled(sample)?;
        sample
            .names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let stored = sample.resolved.scales.get(index);
                Ok(ScaleRow {
                    index,
                    name: name.clone(),
                    label: sample.described(index).0.map(str::to_owned),
                    scale: match stored {
                        Some(scale) => ScaleSpec::of(scale)?,
                        None => self.default_spec(&sample, index),
                    },
                    stored: stored.is_some(),
                    calculated: sample.calculated().contains(&index),
                })
            })
            .collect()
    }

    /// Every parameter of a sample by its position: the file's own, then the
    /// results of its matrix, its derived ones and those of embeddings.
    pub fn parameter_rows(&self, sample: u64) -> Result<Vec<ParameterRow>, AppError> {
        let sample = self.sampled(sample)?;
        Ok(sample
            .names
            .iter()
            .enumerate()
            .map(|(position, name)| {
                let (label, range) = sample.described(position);
                ParameterRow {
                    position,
                    name: name.clone(),
                    label: label.map(str::to_owned),
                    range: range.is_finite().then_some(range),
                    calculated: sample.calculated().contains(&position),
                }
            })
            .collect())
    }

    /// Sets the axis scale of a parameter, on one sample or on every sample
    /// that has a parameter of that name, as one step of undo.
    ///
    /// Without a scale the parameter goes back to FlowGo's default. Where a
    /// gate is on the parameter the default is stored, since a gate counts
    /// on its scale.
    pub fn set_scale(&self, arguments: SetAxisScale) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let first = Sampled::of(open, arguments.sample)?;
        first.check(arguments.parameter)?;
        let name = first.names[arguments.parameter].clone();
        let chosen = arguments.scale.map(|spec| spec.scale()).transpose()?;

        let mut samples = vec![first];
        if arguments.all {
            let others: Vec<u64> = open
                .samples
                .keys()
                .copied()
                .filter(|id| *id != arguments.sample)
                .collect();
            for id in others {
                // A sample with a damaged parameter list is left as it is.
                if let Ok(other) = Sampled::of(open, id)
                    && other.position(&name).is_some()
                {
                    samples.push(other);
                }
            }
        }
        let mut commands: Vec<Box<dyn Command + Send>> = Vec::new();
        for sample in &samples {
            let scale = match (&chosen, sample.position(&name)) {
                (Some(scale), _) => Some(scale.clone()),
                (None, Some(position)) if sample.gated_on(&name) => {
                    Some(self.built(self.default_spec(sample, position))?)
                }
                (None, _) => None,
            };
            commands.push(Box::new(SetScale {
                tree: sample.key.clone(),
                parameter: name.clone(),
                scale,
                nudge: arguments.nudge && samples.len() == 1,
            }));
        }
        if !arguments.all {
            commands.extend(sync_commands(open, arguments.sample)?);
        }
        let merge_key = arguments.nudge.then(|| format!("scales.set|{name}|all"));
        let label = if arguments.all {
            format!("Change the scale of {name} on every sample")
        } else {
            format!("Change the scale of {name} on {}", samples[0].record.place())
        };
        execute(open, commands, label, merge_key)
    }

    /// Counts a population of `sample` into the bins of a plot: a histogram
    /// of the parameter at `x_at`, or a grid when `y_at` names a second one.
    pub(crate) fn plot_counts(
        &self,
        sample: &Sampled,
        x_at: usize,
        y_at: Option<usize>,
        population: Option<u64>,
        bins: Option<u32>,
    ) -> Result<Counted, AppError> {
        let axis = |position: usize, bins: u32| -> Result<(Axis, Placer), AppError> {
            let (scale, stored) = self.scale_at(sample, position)?;
            Ok((
                Axis::of(
                    position,
                    &sample.names[position],
                    sample.described(position).0,
                    &scale,
                    stored,
                )?,
                Placer::new(&scale, bins)?,
            ))
        };
        let bins = bins.unwrap_or(if y_at.is_some() { GRID_BINS } else { HISTOGRAM_BINS });
        let (x_axis, x_placer) = axis(x_at, bins)?;
        let y = y_at.map(|y| axis(y, bins)).transpose()?;

        let mut wanted = vec![x_at];
        wanted.extend(y_at.filter(|y| *y != x_at));
        // All events need no gates, so none are evaluated for them.
        let (held, mut source) = match population {
            Some(_) => {
                let (held, source) = self.evaluate(sample, &wanted)?;
                (Some(held), source)
            }
            None => (None, self.source(sample, &wanted)?),
        };
        let mask = match (population, &held) {
            (Some(id), Some(held)) => Some(held.mask(PopulationId(id)).ok_or_else(|| sample.not_shown(id))?),
            _ => None,
        };

        let counts = match (&y, y_at) {
            (Some((_, y_placer)), Some(y_at)) => {
                plot::grid(&mut source, (x_at, &x_placer), (y_at, y_placer), mask)?
            }
            _ => plot::histogram(&mut source, (x_at, &x_placer), mask)?,
        };
        Ok(Counted {
            x: x_axis,
            y: y.map(|(axis, _)| axis),
            bins,
            counts,
            events: source.event_count(),
        })
    }

    /// Up to about `at_most` values of the parameter at `position` among
    /// the events of a population of `sample`, taken at even steps through
    /// them. Without a population they come from every event.
    pub(crate) fn population_values(
        &self,
        sample: &Sampled,
        position: usize,
        population: Option<u64>,
        at_most: usize,
    ) -> Result<Vec<f64>, AppError> {
        sample.check(position)?;
        // All events need no gates, so none are evaluated for them.
        let (held, mut source) = match population {
            Some(_) => {
                let (held, source) = self.evaluate(sample, &[position])?;
                (Some(held), source)
            }
            None => (None, self.source(sample, &[position])?),
        };
        let mask = match (population, &held) {
            (Some(id), Some(held)) => Some(held.mask(PopulationId(id)).ok_or_else(|| sample.not_shown(id))?),
            _ => None,
        };
        plot::values(&mut source, position, mask, at_most)
    }

    /// The counts of a plot of one population of a sample: a grid for two
    /// parameters, a row of bins for one.
    ///
    /// Each axis is on the parameter's scale, stored or default, and the
    /// frame's header carries the axes ready to draw.
    ///
    /// With a control the events are that sample's, on the scales and in
    /// the gates of `sample`, and the header also gives how many of them
    /// are inside each of those gates.
    pub fn plot_frame(&self, arguments: &PlotArgs) -> Result<Frame, AppError> {
        let sample = self.sampled(arguments.sample)?;
        if let Some(control) = arguments.control {
            return self.control_frame(&sample, control, arguments);
        }
        let counted = self.plot_counts(
            &sample,
            arguments.x,
            arguments.y,
            arguments.population,
            arguments.bins,
        )?;
        counted.frame(&sample, arguments.population)
    }

    /// A control the way it lies behind a plot of `sample`: its events in
    /// the gates of `sample` and on the plot's scales. Also gives where the
    /// control has the parameters of the plot's axes.
    pub(crate) fn behind(
        &self,
        sample: &Sampled,
        control: u64,
        x: usize,
        y: Option<usize>,
    ) -> Result<(Sampled, usize, Option<usize>), AppError> {
        let mut behind = self.sampled(control)?.gated_as(sample);
        // An axis with no stored scale is on the default of the sample in
        // front, which may differ from the control's.
        let mut place = |position: usize| -> Result<usize, AppError> {
            let (scale, _) = self.scale_at(sample, position)?;
            let name = &sample.names[position];
            let at = behind.position(name).ok_or_else(|| {
                AppError::invalid(format!("{} has no parameter {name}.", behind.record.name))
            })?;
            behind.resolved.scales.set(at, scale);
            Ok(at)
        };
        let x = place(x)?;
        let y = y.map(&mut place).transpose()?;
        Ok((behind, x, y))
    }

    /// The frame of a control's events behind a plot of `sample`.
    fn control_frame(&self, sample: &Sampled, control: u64, arguments: &PlotArgs) -> Result<Frame, AppError> {
        let (behind, x, y) = self.behind(sample, control, arguments.x, arguments.y)?;
        let counted = self.plot_counts(&behind, x, y, arguments.population, arguments.bins)?;
        let mut frame = counted.frame(sample, arguments.population)?;

        let mut gates: Vec<serde_json::Value> = Vec::new();
        if let Some(def) = &behind.def
            && !behind.resolved.tree.is_empty()
        {
            let (held, _) = self.evaluate(&behind, &[])?;
            for (id, stored) in def.populations() {
                let count = held.count(id);
                let parent = match stored.parent {
                    Some(parent) => held.count(parent),
                    None => Some(behind.record.events),
                };
                gates.push(serde_json::json!({
                    "id": id.0,
                    "count": count,
                    "of_parent": percent(count, parent),
                }));
            }
        }
        frame.header["control"] = control.into();
        frame.header["gates"] = gates.into();
        Ok(frame)
    }

    /// The scales of a sample with one for each of these parameters: some
    /// statistics are taken on the parameter's scale.
    fn statistic_scales(&self, sample: &Sampled, parameters: &[ParameterId]) -> Result<Scales, AppError> {
        let mut scales = sample.resolved.scales.clone();
        for parameter in parameters {
            if scales.get(*parameter).is_none() {
                scales.set(*parameter, self.built(self.default_spec(sample, *parameter))?);
            }
        }
        Ok(scales)
    }

    /// One statistic of a sample with the numbers behind it, computed over
    /// the same events and scales as [`Session::statistics`].
    pub(crate) fn statistic_work(
        &self,
        sample: &Sampled,
        spec: &StatSpec,
    ) -> Result<(StatRequest, StatWork), AppError> {
        let request = spec.request()?;
        let parameters: Vec<ParameterId> = spec.parameter.into_iter().collect();
        for parameter in &parameters {
            sample.check(*parameter)?;
        }
        sample.shown(spec.population)?;
        sample.shown(spec.of)?;
        let scales = self.statistic_scales(sample, &parameters)?;
        let (held, mut source) = self.evaluate(sample, &parameters)?;
        let work = held.work(&sample.resolved.tree, &scales, &mut source, request)?;
        Ok((request, work))
    }

    /// Statistics of populations of a sample, in request order.
    pub fn statistics(&self, arguments: &StatArgs) -> Result<StatReply, AppError> {
        let sample = self.sampled(arguments.sample)?;
        if !arguments.off_scale {
            let (_, values) = self.values_of(&sample, &arguments.requests)?;
            let off_scale = Vec::new();
            return Ok(StatReply { values, off_scale });
        }
        let (values, mut off_scale) = self.statistics_of(&sample, &arguments.requests)?;
        for share in &mut off_scale {
            *share = share.filter(OffScaleShare::worth_saying);
        }
        if off_scale.iter().all(Option::is_none) {
            off_scale.clear();
        }
        Ok(StatReply { values, off_scale })
    }

    /// Statistics of a sample, and how far each rests on cells off scale.
    pub(crate) fn statistics_of(
        &self,
        sample: &Sampled,
        specs: &[StatSpec],
    ) -> Result<(Vec<Option<f64>>, Shares), AppError> {
        let (requests, values) = self.values_of(sample, specs)?;
        Ok((values, self.off_scale_shares(sample, &requests)?))
    }

    fn values_of(
        &self,
        sample: &Sampled,
        specs: &[StatSpec],
    ) -> Result<(Vec<StatRequest>, Vec<Option<f64>>), AppError> {
        let mut requests: Vec<StatRequest> = Vec::with_capacity(specs.len());
        let mut parameters: Vec<ParameterId> = Vec::new();
        for spec in specs {
            requests.push(spec.request()?);
            sample.shown(spec.population)?;
            sample.shown(spec.of)?;
            if let Some(parameter) = spec.parameter {
                sample.check(parameter)?;
                if !parameters.contains(&parameter) {
                    parameters.push(parameter);
                }
            }
        }
        let scales = self.statistic_scales(sample, &parameters)?;
        let (held, mut source) = self.evaluate(sample, &parameters)?;
        let values = held.statistics(&sample.resolved.tree, &scales, &mut source, &requests)?;
        let finite = |value: Option<f64>| value.filter(|v| v.is_finite());
        Ok((requests, values.into_iter().map(finite).collect()))
    }
}
