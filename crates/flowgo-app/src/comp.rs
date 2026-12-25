//! Compensation and unmixing from control samples, for the interface.
//!
//! The person picks the control samples and says what each one is for:
//! unstained, or a single stain with its name. The engine does the rest
//! ([`flowgo_comp::auto`]): it finds each stain's detector and its stained
//! and unstained events, and builds the matrix. For a spectral instrument
//! it can also find the cells' own glow in the unstained controls
//! ([`flowgo_comp::autofluor`]) and add it to the matrix as rows of its
//! own, so that it is taken out of every stain.
//!
//! Nothing is saved by looking. `comp.run` answers with a [`Preview`]: every
//! control as the engine saw it, the signatures, and the matrix. `comp.apply`
//! then stores that matrix and gives it to the chosen samples as one step
//! of undo. The matrix and the samples' use of it are stored the way
//! [`flowgo_analysis`] stores them, so gating reads them like any matrix.
//! What the matrix was made from is kept beside it under [`SETUP_KIND`].

use std::collections::HashSet;
use std::fs::File;
use std::path::Path;

use flowgo_analysis::{
    AssignMatrix, Batch, MATRIX_KIND, MatrixId, RemoveMatrix, SAMPLE_MATRIX_KIND, assignment_to_bytes,
    created_matrices, matrix_key, matrix_to_bytes,
};
use flowgo_cache::{EventCache, SourceId};
use flowgo_comp::auto::{self, Analysis, AutoOptions, Channels, Control, Detector, Outcome, Role};
use flowgo_comp::autofluor::{AfModel, AfOptions, UnstainedEvents};
use flowgo_comp::below_zero::{BelowZero, BelowZeroOptions, Low};
use flowgo_comp::borrowed::{self, Borrowed};
use flowgo_comp::carried::CarriedOptions;
use flowgo_comp::controls::BuildOptions;
use flowgo_comp::leftover::{Leftover, LeftoverOptions};
use flowgo_comp::quality::{self, Grade, PoolOptions, Pooled, Reason};
use flowgo_comp::{CompError, Output, SpilloverMatrix};
use flowgo_fcs::FcsFile;
use flowgo_journal::{Command, CommandError, Edit, Step};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::error::AppError;
use crate::lost_gates::{LostGates, lost};
use crate::sample::SampleRecord;
use crate::session::{Open, Session, WorkspaceState, run};

/// The journal kind of the record of what a matrix was made from. Its id is
/// the matrix's, and its value is a [`Setup`] as JSON.
pub const SETUP_KIND: &str = "comp.setup";

/// An instrument with at least this many fluorescence detectors is taken
/// for a spectral one when its name does not say.
const SPECTRAL_DETECTORS: usize = 32;

/// What a control sample is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlUse {
    /// Cells or beads without any stain.
    Unstained,
    /// One stain only.
    Stain,
    /// Not said: the sample's name and its events decide.
    Auto,
}

/// One control sample and what the person says about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlSpec {
    /// The sample's id.
    pub sample: u64,
    /// What it is for.
    #[serde(rename = "use")]
    pub usage: ControlUse,
    /// The name of its stain, such as "PE". Without one the stain is named
    /// after the detector it is brightest in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stain: Option<String>,
    /// The detector that measures its stain, by name. Without one the
    /// engine finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detector: Option<String>,
}

/// The two kinds of matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// One detector per stain, for a conventional instrument.
    Compensation,
    /// Every detector for every stain, for a spectral instrument.
    Spectral,
}

/// The arguments of `comp.channels`.
#[derive(Debug, Clone, Deserialize)]
pub struct ChannelArgs {
    /// The samples whose detectors are asked for. The first one that is in
    /// the workspace answers.
    pub samples: Vec<u64>,
}

/// A fluorescence detector of the controls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DetectorRow {
    /// The parameter's name.
    pub name: String,
    /// The stain the instrument names for it, when it names one.
    pub stain: Option<String>,
}

/// The reply of `comp.channels`: what the screen offers before a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChannelReply {
    /// The fluorescence detectors, in the file's order.
    pub detectors: Vec<DetectorRow>,
    /// The method that suits the instrument.
    pub method: Method,
    /// The instrument's name, when the file gives one.
    pub cytometer: Option<String>,
}

/// The arguments of `comp.run`.
#[derive(Debug, Clone, Deserialize)]
pub struct RunArgs {
    /// The control samples and their uses.
    pub controls: Vec<ControlSpec>,
    /// The kind of matrix to build.
    pub method: Method,
    /// Find the autofluorescence of the unstained controls and add it to a
    /// spectral matrix as rows.
    #[serde(default)]
    pub autofluorescence: bool,
    /// The samples the matrix is for. They are not changed: their events
    /// are looked at for light that no row of the matrix explains, which
    /// the controls cannot show.
    #[serde(default)]
    pub samples: Vec<u64>,
    /// The matrix's name. Without one it is named after the method.
    #[serde(default)]
    pub name: Option<String>,
}

/// One control as the engine saw it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ControlRow {
    /// The sample's id.
    pub sample: u64,
    /// The sample's name.
    pub name: String,
    /// `unstained`, `stain` or `failed`.
    pub outcome: &'static str,
    /// The name of its stain. `None` unless it is a stain.
    pub stain: Option<String>,
    /// The detector its stain is brightest in, as a position among the
    /// detectors.
    pub detector: Option<usize>,
    /// True for the unstained control the stains were compared with.
    pub reference: bool,
    /// The events of the sample.
    pub events: u64,
    /// The events that were looked at: on scale and inside the scatter
    /// gate.
    pub gated: u64,
    /// The stained events its signature rests on.
    pub positive: Option<u64>,
    /// The unstained events they were compared with.
    pub negative: Option<u64>,
    /// The stain index: how far the stained events stand from the
    /// unstained ones.
    pub separation: Option<f64>,
    /// Its spectrum over the detectors, with the brightest at 1: for a
    /// stain what the stain adds, for an unstained control its glow.
    pub signal: Option<Vec<f64>>,
    /// Why it could not be used, as a sentence.
    pub problem: Option<String>,
    /// For a stained control, how far it can be trusted on its own: "good",
    /// "weak" or "poor".
    pub grade: Option<String>,
    /// For a stained control, whether it went into its stain's signature.
    /// Of several controls of one stain only the best that agree are used.
    pub used: Option<bool>,
    /// For a stained control, how alike its signature is to the one its
    /// stain got (1 is the same shape).
    pub agreement: Option<f64>,
    /// What the person should know about it, as sentences.
    pub notices: Vec<String>,
}

/// One autofluorescence signature.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AfRow {
    /// Its name, such as "AF 1".
    pub label: String,
    /// Its spectrum over the detectors, with the brightest at 1.
    pub signal: Vec<f64>,
    /// The unstained events it was found from.
    pub events: u64,
    /// The median amount of it in those events, in the units of its
    /// brightest detector.
    pub brightness: f64,
}

/// The autofluorescence found in the unstained controls.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AfReport {
    /// The signatures, the most common first.
    pub signatures: Vec<AfRow>,
    /// The unstained events that were looked at.
    pub events: u64,
    /// How much of those events the signatures describe, from 0 to 1.
    pub explained: Option<f64>,
}

/// One row of a matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputSpec {
    /// The detector the result is named after.
    pub detector: String,
    /// What it measures, such as "PE" or "AF 1".
    #[serde(default)]
    pub label: Option<String>,
    /// The name of the result as a parameter, such as "Comp-B5 (575)-A".
    /// The engine fills it in and does not read it.
    #[serde(default)]
    pub name: String,
}

/// A matrix as the interface sees it and sends it back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatrixSpec {
    /// The matrix's name.
    pub name: String,
    /// True for a spectral unmixing matrix.
    pub spectral: bool,
    /// The detectors, one per column.
    pub detectors: Vec<String>,
    /// The results, one per row.
    pub outputs: Vec<OutputSpec>,
    /// One value per output and detector, row by row.
    pub values: Vec<f64>,
}

impl MatrixSpec {
    /// The matrix in the interface's form.
    pub fn of(matrix: &SpilloverMatrix) -> MatrixSpec {
        let names = matrix.output_names();
        MatrixSpec {
            name: matrix.name.clone(),
            spectral: matrix.spectral,
            detectors: matrix.detectors().to_vec(),
            outputs: matrix
                .outputs()
                .iter()
                .zip(names)
                .map(|(output, name)| OutputSpec {
                    detector: output.detector.clone(),
                    label: output.label.clone(),
                    name,
                })
                .collect(),
            values: matrix.values().to_vec(),
        }
    }

    /// The matrix, checked as any matrix is.
    pub fn matrix(&self) -> Result<SpilloverMatrix, AppError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(AppError::invalid("The matrix needs a name."));
        }
        let outputs = self
            .outputs
            .iter()
            .map(|output| Output {
                detector: output.detector.clone(),
                label: output.label.clone().filter(|label| !label.trim().is_empty()),
                infix: None,
            })
            .collect();
        let mut matrix = SpilloverMatrix::new(name, outputs, self.detectors.clone(), self.values.clone())
            .map_err(|e| comp_error(&e))?;
        matrix.spectral = self.spectral;
        Ok(matrix)
    }
}

/// The reply of `comp.run`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Preview {
    /// The kind of matrix that was asked for.
    pub method: Method,
    /// The fluorescence detectors of the controls.
    pub detectors: Vec<DetectorRow>,
    /// One row per control, in the order given.
    pub controls: Vec<ControlRow>,
    /// The autofluorescence found, when it was asked for and found.
    pub autofluorescence: Option<AfReport>,
    /// The matrix, when one could be built.
    pub matrix: Option<MatrixSpec>,
    /// Why there is no matrix, as a sentence.
    pub problem: Option<String>,
    /// What else the person should know, as sentences.
    pub notes: Vec<String>,
    /// How far the matrix can be trusted, when one was built.
    pub quality: Option<Quality>,
    /// The stains that got no row for their color, also when no matrix
    /// could be built.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wrong_color: Vec<WrongColor>,
}

/// Controls of one stain that show only another stain's light.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowsOnly {
    /// The stain whose light they show.
    pub stain: String,
    /// How many controls.
    pub controls: usize,
}

/// One stain of a matrix and how far its signature can be trusted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StainRow {
    /// The stain's name.
    pub stain: String,
    /// The detector that measures it.
    pub detector: String,
    /// "good", "weak" or "poor".
    pub grade: String,
    /// The stain index of its best control: how much brighter the stained
    /// events are than the unstained ones, over twice the unstained spread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stain_index: Option<f64>,
    /// The stained events behind the signature.
    pub stained: u64,
    /// How many controls carried the stain.
    pub controls: usize,
    /// The samples whose events went into the signature.
    pub used: Vec<u64>,
    /// The one among them with the highest stain index.
    pub best: u64,
    /// The lowest agreement among the controls used, when there were
    /// several (1 is the same shape).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreement: Option<f64>,
    /// What is doubtful about the signature, as sentences.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
    /// The controls left out because they show another stain's light and
    /// none of this one's, by that other stain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shows_only: Vec<ShowsOnly>,
    /// The row of the matrix most like this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest: Option<String>,
    /// How alike the two are (1 is the same shape).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub similarity: Option<f64>,
    /// How much wider the other rows make this stain's results than they
    /// would be with this stain alone (1 is no wider).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread_factor: Option<f64>,
    /// Where the unstained controls land in this stain after unmixing:
    /// their median, which is near zero when the matrix takes
    /// autofluorescence out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_median: Option<f64>,
    /// And their robust standard deviation, the stain's noise floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_spread: Option<f64>,
}

/// Light in the samples that no row of the matrix explains, such as that of
/// a dye without a control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnexplainedLight {
    /// The samples that carry it.
    pub samples: Vec<u64>,
    /// How many samples were looked at.
    pub looked_at: usize,
    /// The detectors in which most of it is left, the strongest first.
    pub detectors: Vec<String>,
    /// How much of the light of a cell that carries it stays unexplained.
    pub share: f64,
}

/// A sample in which part of the cells read below zero in a detector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LowSample {
    /// The sample.
    pub sample: u64,
    /// The detector in which the most of its cells do.
    pub detector: String,
    /// The share of its cells that do.
    pub share: f64,
}

/// Samples whose cells read below zero in detectors where every cell should
/// give off some light. The instrument wrote these values: no matrix makes
/// them or takes them away.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadsLow {
    /// The samples, the one with the largest share first.
    pub samples: Vec<LowSample>,
    /// How many samples were looked at.
    pub looked_at: usize,
    /// The detectors that read low in the most samples, at most three.
    pub detectors: Vec<String>,
    /// The stains that shine in those detectors, which come out too low in
    /// such cells.
    pub stains: Vec<String>,
}

/// A stain that got no row because its controls have the wrong color.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrongColor {
    /// The stain's name.
    pub stain: String,
    /// The dye that name speaks of, such as "PE".
    pub dye: String,
    /// The detector its controls are brightest in.
    pub detector: String,
    /// The detector the dye should be brightest in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// The controls that were turned down for it.
    pub controls: Vec<u64>,
    /// Samples among those the matrix is for that show the dye's light
    /// well, the brightest first, at most five.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brighter: Vec<u64>,
}

/// How many brighter samples are named for a stain without a row.
const BRIGHTER: usize = 5;

/// How far a matrix can be trusted: kept with the matrix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    /// The grade of the weakest stain: "good", "weak" or "poor".
    pub grade: String,
    /// One row per stain, in the matrix's order.
    pub stains: Vec<StainRow>,
    /// The unstained events the background figures were taken from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unstained_events: Option<u64>,
    /// The autofluorescence rows of the matrix.
    #[serde(default)]
    pub autofluorescence_rows: usize,
    /// The share of the unstained controls' light those rows explain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autofluorescence_explained: Option<f64>,
    /// How many of the samples the matrix is for were looked at for light
    /// that no row explains and for detectors that read below zero. `None` when that was not checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples_checked: Option<usize>,
    /// That light, when enough of them carry the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unexplained: Option<UnexplainedLight>,
    /// Those of the samples looked at whose cells read below zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads_low: Option<ReadsLow>,
    /// The stains that were given controls and have no row, because those
    /// controls have the wrong color.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wrong_color: Vec<WrongColor>,
}

/// The arguments of `comp.apply`.
#[derive(Debug, Clone, Deserialize)]
pub struct ApplyArgs {
    /// The matrix to store, as `comp.run` gave it.
    pub matrix: MatrixSpec,
    /// The samples that get the matrix. May be empty: the matrix is then
    /// only stored.
    #[serde(default)]
    pub samples: Vec<u64>,
    /// What the matrix was made from, kept with it.
    #[serde(default)]
    pub setup: Setup,
    /// Stop before anything is stored when gates of the samples would lose
    /// a parameter they are on. The reply then says which, in `held`.
    #[serde(default)]
    pub hold: bool,
}

/// What a matrix was made from: kept with the matrix so that the screen can
/// show it and start again from it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    /// The controls and their uses.
    #[serde(default)]
    pub controls: Vec<ControlSpec>,
    /// Whether autofluorescence was looked for.
    #[serde(default)]
    pub autofluorescence: bool,
    /// How far the matrix could be trusted when it was built, as `comp.run`
    /// said it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<Quality>,
}

/// The arguments of `comp.assign`.
#[derive(Debug, Clone, Deserialize)]
pub struct AssignArgs {
    /// The matrix, or nothing to take the samples' matrix away.
    #[serde(default)]
    pub matrix: Option<u64>,
    /// The samples.
    pub samples: Vec<u64>,
    /// Stop before anything is stored when gates of the samples would lose
    /// a parameter they are on. The reply then says which, in `held`.
    #[serde(default)]
    pub hold: bool,
}

/// The arguments of `comp.get`.
#[derive(Debug, Clone, Deserialize)]
pub struct MatrixArgs {
    /// The matrix's id.
    pub id: u64,
}

/// The arguments of `comp.remove`.
#[derive(Debug, Clone, Deserialize)]
pub struct RemoveArgs {
    /// The matrix's id.
    pub id: u64,
    /// Stop before anything is stored when gates of the samples would lose
    /// a parameter they are on. The reply then says which, in `held`.
    #[serde(default)]
    pub hold: bool,
}

/// A sample that was left out of a step, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeftOut {
    /// The sample's id.
    pub sample: u64,
    /// The sample's name, when it is in the workspace.
    pub name: Option<String>,
    /// Why, as a sentence.
    pub reason: String,
}

/// The reply to a step that changes matrices.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompReport {
    /// False when there was nothing to do.
    pub done: bool,
    /// The step's name, as undo shows it.
    pub label: Option<String>,
    /// The matrix that was stored, for `comp.apply`.
    pub matrix: Option<u64>,
    /// The samples that got the matrix, or lost theirs.
    pub assigned: Vec<u64>,
    /// The samples that were left out.
    pub left_out: Vec<LeftOut>,
    /// The gates that would have been lost, when the step was to hold for
    /// them. Nothing was stored then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<LostGates>,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// A stored matrix in the list of `comp.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MatrixRow {
    /// The matrix's id.
    pub id: u64,
    /// The matrix's name.
    pub name: String,
    /// True for a spectral unmixing matrix.
    pub spectral: bool,
    /// What its rows measure: the label, or else the detector.
    pub outputs: Vec<String>,
    /// How many detectors it reads.
    pub detectors: usize,
    /// The samples that use it.
    pub samples: Vec<u64>,
}

/// The reply of `comp.get`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StoredMatrix {
    /// The matrix's id.
    pub id: u64,
    /// The matrix.
    pub matrix: MatrixSpec,
    /// The samples that use it.
    pub samples: Vec<u64>,
    /// What it was made from, when FlowGo made it from controls.
    pub setup: Option<Setup>,
}

/// A sentence from a fragment such as "too few events".
fn sentence(text: &str) -> String {
    let text = text.trim().trim_end_matches('.');
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// What went wrong in the compensation code, in the interface's terms.
pub(crate) fn comp_error(error: &CompError) -> AppError {
    match error {
        CompError::Invalid(what) | CompError::Singular(what) | CompError::Mismatch(what) => {
            AppError::invalid(sentence(what))
        }
        CompError::Cache(_) => AppError::new("cache", error.to_string()),
        CompError::Fcs(_) => AppError::new("fcs", error.to_string()),
        other => AppError::invalid(sentence(&other.to_string())),
    }
}

/// The reason inside an error of the compensation code, as a sentence.
fn reason(error: &CompError) -> String {
    comp_error(error).message
}

fn text(value: Option<&String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// Whether the parameter at `at` is a detector of a file that is still to be
/// unmixed: one of so many that the instrument is a spectral one. A file
/// that was unmixed before it was exported has one parameter a stain.
pub(crate) fn is_raw_spectral(sample: &Sampled, at: usize) -> bool {
    let parameters =
        (0..sample.file_parameters()).map(|at| (sample.names[at].as_str(), sample.described(at).0));
    let detectors = Channels::from_names(parameters).detectors;
    detectors.len() >= SPECTRAL_DETECTORS && detectors.contains(&at)
}

/// True when the instrument's name says it is a spectral one.
fn named_spectral(cytometer: &str) -> bool {
    let name = cytometer.to_lowercase();
    [
        "discover",
        "aurora",
        "northern lights",
        "id7000",
        "spectr",
        "bigfoot",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// Scales a spectrum so that its brightest detector is 1 and nothing is
/// below 0. `None` when it has no signal.
fn peak_scaled(values: impl Iterator<Item = f64>) -> Option<Vec<f64>> {
    let values: Vec<f64> = values.collect();
    let peak = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (peak.is_finite() && peak > 0.0).then(|| values.iter().map(|value| (value / peak).max(0.0)).collect())
}

/// A sample's record, copied out of the workspace so that the lock can be
/// let go.
struct Picked {
    id: u64,
    record: SampleRecord,
}

impl Picked {
    fn of(open: &Open, sample: u64) -> Result<Picked, AppError> {
        let record = open
            .samples
            .get(&sample)
            .cloned()
            .ok_or_else(|| AppError::not_found(format!("The workspace has no sample {sample}.")))?;
        Ok(Picked { id: sample, record })
    }

    fn open(&self) -> Result<FcsFile<File>, AppError> {
        let path = Path::new(&self.record.path);
        if !path.is_file() {
            return Err(AppError::not_found(format!(
                "{} is no longer at {}.",
                self.record.name, self.record.path
            )));
        }
        FcsFile::open(path).map_err(|e| AppError::fcs(path, &e))
    }
}

fn detector_rows(detectors: &[Detector]) -> Vec<DetectorRow> {
    detectors
        .iter()
        .map(|detector| DetectorRow {
            name: detector.name.clone(),
            stain: detector.fluorochrome.clone(),
        })
        .collect()
}

/// The rows of the preview, one per control.
fn control_rows(picked: &[Picked], analysis: &Analysis, pooled: &Pooled) -> Vec<ControlRow> {
    picked
        .iter()
        .zip(&analysis.controls)
        .enumerate()
        .map(|(at, (sample, report))| {
            let mut row = ControlRow {
                sample: sample.id,
                name: sample.record.name.clone(),
                outcome: "failed",
                stain: None,
                detector: None,
                reference: analysis.unstained == Some(at),
                events: sample.record.events,
                gated: report.gated.count(),
                positive: None,
                negative: None,
                separation: None,
                signal: None,
                problem: None,
                grade: None,
                used: None,
                agreement: None,
                notices: report.notices.iter().map(|n| sentence(&n.to_string())).collect(),
            };
            match &report.outcome {
                Outcome::Unstained { medians } => {
                    row.outcome = "unstained";
                    row.signal = peak_scaled(medians.iter().copied());
                }
                Outcome::Stain(stain) => {
                    row.outcome = "stain";
                    row.stain = Some(report.label.clone());
                    row.detector = Some(stain.primary);
                    row.positive = Some(stain.positive.count());
                    row.negative = Some(stain.negative.count());
                    row.separation = stain.separation.is_finite().then_some(stain.separation);
                    row.signal = peak_scaled(
                        stain
                            .positive_medians
                            .iter()
                            .zip(&stain.negative_medians)
                            .map(|(positive, negative)| positive - negative),
                    );
                }
                Outcome::Failed(problem) => row.problem = Some(sentence(&problem.to_string())),
            }
            if let Some(refused) = pooled.refused.iter().find(|r| r.controls.contains(&at)) {
                row.used = Some(false);
                row.notices.push(sentence(
                    &Reason::WrongColour(pooled.detectors[refused.peak].clone()).to_string(),
                ));
            }
            if let Some(found) = pooled.control(at) {
                if found.reasons.contains(&quality::Reason::Carried) {
                    // Too dim to stand out in a detector, so the analysis
                    // refused it; the look by color found it.
                    let stain = &pooled.stains[found.stain];
                    row.outcome = "stain";
                    row.problem = None;
                    row.stain = Some(stain.label.clone());
                    row.detector = Some(stain.primary);
                    row.positive = Some(found.stained);
                    row.negative = None;
                    row.separation = found.index.is_finite().then_some(found.index);
                    row.signal = found
                        .used
                        .then(|| peak_scaled(stain.positive.iter().zip(&stain.negative).map(|(p, n)| p - n)))
                        .flatten();
                    row.notices = vec![sentence(&quality::Reason::Carried.to_string())];
                }
                row.grade = Some(found.grade.to_string());
                row.used = Some(found.used);
                row.agreement = found.agreement.is_finite().then_some(found.agreement);
                // The grade already says dim or few events; the notices of
                // the control say the same. Only what the comparison with
                // the stain's other controls found is new.
                row.notices.extend(
                    found
                        .reasons
                        .iter()
                        .filter(|reason| matches!(reason, Reason::Differs(_) | Reason::WrongColour(_)))
                        .map(|reason| sentence(&reason.to_string())),
                );
            }
            row
        })
        .collect()
}

/// Stores a matrix with what it was made from and gives it to samples, as
/// one step.
struct StoreMatrix {
    matrix: SpilloverMatrix,
    setup: Vec<u8>,
    trees: Vec<String>,
}

impl Command for StoreMatrix {
    fn kind(&self) -> &str {
        "comp.apply"
    }

    fn label(&self) -> String {
        match self.trees.len() {
            0 => format!("Save matrix {}", self.matrix.name),
            1 => format!("Apply matrix {} to 1 sample", self.matrix.name),
            count => format!("Apply matrix {} to {count} samples", self.matrix.name),
        }
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        let id = MatrixId(edit.new_id());
        let key = matrix_key(id);
        edit.put(MATRIX_KIND, &key, &matrix_to_bytes(&self.matrix))?;
        edit.put(SETUP_KIND, &key, &self.setup)?;
        for tree in &self.trees {
            edit.put(SAMPLE_MATRIX_KIND, tree, &assignment_to_bytes(id))?;
        }
        Ok(())
    }
}

/// Deletes a matrix and the record of what it was made from. The samples
/// that used it are left with none.
struct DropMatrix {
    id: MatrixId,
    name: String,
}

impl Command for DropMatrix {
    fn kind(&self) -> &str {
        "comp.remove"
    }

    fn label(&self) -> String {
        format!("Delete matrix {}", self.name)
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        RemoveMatrix { id: self.id }.apply(edit)?;
        edit.delete(SETUP_KIND, &matrix_key(self.id))?;
        Ok(())
    }
}

fn comp_report(
    open: &Open,
    step: Option<Step>,
    assigned: Vec<u64>,
    left_out: Vec<LeftOut>,
) -> Result<CompReport, AppError> {
    let matrix = step
        .as_ref()
        .and_then(|step| created_matrices(step).first().map(|id| id.0));
    Ok(CompReport {
        done: step.is_some(),
        label: step.map(|step| step.label),
        matrix,
        assigned,
        left_out,
        held: None,
        state: open.state()?,
    })
}

/// The reply of a step that stopped because gates would be lost.
fn held_report(open: &Open, held: LostGates, left_out: Vec<LeftOut>) -> Result<CompReport, AppError> {
    Ok(CompReport {
        held: Some(held),
        ..comp_report(open, None, Vec::new(), left_out)?
    })
}

/// The samples of `ids` that can use `matrix`, and the ones that cannot.
/// A spectral matrix needs every one of its detectors. A compensation
/// matrix skips the detectors a sample lacks, so it needs only one.
fn fitting(open: &Open, ids: &[u64], matrix: &SpilloverMatrix) -> (Vec<u64>, Vec<LeftOut>) {
    let mut seen = HashSet::new();
    let mut fits = Vec::new();
    let mut left_out = Vec::new();
    for id in ids.iter().copied().filter(|id| seen.insert(*id)) {
        let Some(record) = open.samples.get(&id) else {
            left_out.push(LeftOut {
                sample: id,
                name: None,
                reason: "It is not in the workspace.".to_owned(),
            });
            continue;
        };
        let names: HashSet<&str> = open
            .panels
            .get(&record.panel)
            .map(|panel| panel.parameters.iter().map(|p| p.name.as_str()).collect())
            .unwrap_or_default();
        let missing: Vec<&str> = matrix
            .detectors()
            .iter()
            .map(String::as_str)
            .filter(|detector| !names.contains(detector))
            .collect();
        let reason = if matrix.spectral {
            missing
                .first()
                .map(|detector| format!("It has no detector {detector}, which the matrix reads."))
        } else if missing.len() == matrix.detectors().len() {
            Some("It has none of the matrix's detectors.".to_owned())
        } else {
            None
        };
        match reason {
            Some(reason) => left_out.push(LeftOut {
                sample: id,
                name: Some(record.name.clone()),
                reason,
            }),
            None => fits.push(id),
        }
    }
    (fits, left_out)
}

fn samples_of(open: &Open, matrix: MatrixId) -> Vec<u64> {
    let mut samples: Vec<u64> = open
        .model
        .assigned_to(matrix)
        .filter_map(|tree| tree.parse().ok())
        .collect();
    samples.sort_unstable();
    samples
}

/// A stain's results are this much wider before the overlap with another
/// row is worth a note.
const WIDE: f64 = 2.0;

fn rounded(value: f64, digits: i32) -> Option<f64> {
    let scale = 10f64.powi(digits);
    value.is_finite().then(|| (value * scale).round() / scale)
}

/// The quality of a matrix built from `pooled`: one row per stain, with
/// what the other rows of the matrix do to it and where the unstained
/// controls land in it.
fn quality_of(
    picked: &[Picked],
    pooled: &Pooled,
    matrix: &SpilloverMatrix,
    background: Option<&(Vec<quality::Background>, u64)>,
    autofluorescence: Option<&AfReport>,
) -> Quality {
    let rows = quality::rows(matrix);
    let name_of = |at: usize| {
        matrix
            .outputs()
            .get(at)
            .map(|output| output.label.clone().unwrap_or_else(|| output.detector.clone()))
    };
    let stains: Vec<StainRow> = pooled
        .stains
        .iter()
        .enumerate()
        .map(|(at, stain)| {
            let row = rows.get(at);
            let nearest = row.and_then(|row| row.nearest);
            let behind = background.and_then(|(outputs, _)| outputs.get(at));
            let mut shows_only: Vec<ShowsOnly> = Vec::new();
            for control in pooled.controls.iter().filter(|control| control.stain == at) {
                for reason in &control.reasons {
                    if let Reason::ShowsOnly(other) = reason {
                        match shows_only.iter_mut().find(|known| known.stain == *other) {
                            Some(known) => known.controls += 1,
                            None => shows_only.push(ShowsOnly {
                                stain: other.clone(),
                                controls: 1,
                            }),
                        }
                    }
                }
            }
            StainRow {
                stain: stain.label.clone(),
                detector: matrix
                    .outputs()
                    .get(at)
                    .map_or_else(|| pooled.detectors[stain.primary].clone(), |o| o.detector.clone()),
                grade: stain.grade.to_string(),
                stain_index: rounded(stain.index, 1),
                stained: stain.stained,
                controls: stain.controls.len(),
                used: stain.used.iter().map(|at| picked[*at].id).collect(),
                best: picked[stain.best].id,
                agreement: stain.agreement.and_then(|value| rounded(value, 3)),
                reasons: stain.reasons.iter().map(|r| sentence(&r.to_string())).collect(),
                shows_only,
                nearest: nearest.and_then(|(other, _)| name_of(other)),
                similarity: nearest.and_then(|(_, alike)| rounded(alike, 3)),
                spread_factor: row.and_then(|row| row.spread).and_then(|v| rounded(v, 2)),
                background_median: behind.and_then(|b| rounded(b.median, 1)),
                background_spread: behind.and_then(|b| rounded(b.spread, 1)),
            }
        })
        .collect();
    let grade = pooled
        .stains
        .iter()
        .map(|stain| stain.grade)
        .min()
        .unwrap_or(Grade::Good);
    Quality {
        grade: grade.to_string(),
        stains,
        unstained_events: background.map(|(_, events)| *events),
        autofluorescence_rows: autofluorescence.map_or(0, |found| found.signatures.len()),
        autofluorescence_explained: autofluorescence
            .and_then(|found| found.explained)
            .and_then(|value| rounded(value, 4)),
        samples_checked: None,
        unexplained: None,
        reads_low: None,
        wrong_color: Vec::new(),
    }
}

/// The least of a stain's light in a detector, as a part of that in its
/// strongest one, at which the stain counts as shining there.
const SHINES: f64 = 0.2;

/// What the samples a matrix is for showed.
struct SampleChecks {
    looked_at: usize,
    unexplained: Option<UnexplainedLight>,
    reads_low: Option<ReadsLow>,
}

/// Looks at the events of `samples` for light that no row of `matrix`
/// explains, and for detectors that read below zero. The first rows of the
/// matrix are those of `stains`. A sample that cannot be read or lacks a
/// detector is passed over: it is no reason to withhold the matrix.
fn check_samples(
    matrix: &SpilloverMatrix,
    unstained: &UnstainedEvents,
    samples: &[Picked],
    stains: &[StainRow],
) -> Result<SampleChecks, CompError> {
    let below = BelowZero::new(unstained, BelowZeroOptions::default());
    let mut low = Vec::new();
    let mut leftover = Leftover::new(matrix, unstained, LeftoverOptions::default())?;
    let mut given = Vec::with_capacity(samples.len());
    for sample in samples {
        let Ok(file) = sample.open() else {
            continue;
        };
        let Ok(cells) = auto::cells_of(&file, unstained.detectors()) else {
            continue;
        };
        leftover.look(&cells)?;
        if let Some(found) = below.look(&cells)? {
            low.push((sample.id, found));
        }
        given.push(sample.id);
    }
    let unexplained = leftover.finish().map(|found| {
        let mut order: Vec<usize> = (0..found.direction.len()).collect();
        order.sort_by(|a, b| found.direction[*b].total_cmp(&found.direction[*a]));
        let half = order.first().map_or(0.0, |first| found.direction[*first] / 2.0);
        UnexplainedLight {
            samples: found.samples.iter().map(|at| given[*at]).collect(),
            looked_at: leftover.looked_at(),
            detectors: order
                .iter()
                .filter(|at| found.direction[**at] >= half)
                .take(3)
                .map(|at| unstained.detectors()[*at].clone())
                .collect(),
            share: rounded(found.share, 3).unwrap_or(0.0),
        }
    });
    Ok(SampleChecks {
        looked_at: leftover.looked_at(),
        unexplained,
        reads_low: reads_low(matrix, unstained.detectors(), stains, &low, leftover.looked_at()),
    })
}

/// Sums up the samples whose cells read below zero, each with the detectors
/// in which they do. `None` when there is none.
fn reads_low(
    matrix: &SpilloverMatrix,
    detectors: &[String],
    stains: &[StainRow],
    low: &[(u64, Low)],
    looked_at: usize,
) -> Option<ReadsLow> {
    let mut samples: Vec<LowSample> = low
        .iter()
        .filter_map(|(sample, found)| {
            let (at, share) = found.detectors.first()?;
            Some(LowSample {
                sample: *sample,
                detector: detectors[*at].clone(),
                share: rounded(*share, 3)?,
            })
        })
        .collect();
    if samples.is_empty() {
        return None;
    }
    samples.sort_by(|a, b| b.share.total_cmp(&a.share));
    let mut counts = vec![0usize; detectors.len()];
    for (at, _) in low.iter().flat_map(|(_, found)| &found.detectors) {
        counts[*at] += 1;
    }
    let mut order: Vec<usize> = (0..counts.len()).filter(|at| counts[*at] > 0).collect();
    order.sort_by(|a, b| counts[*b].cmp(&counts[*a]));
    order.truncate(3);
    let shines = |row: &[f64]| {
        let peak = row.iter().copied().fold(0.0, f64::max);
        order
            .iter()
            .filter_map(|at| matrix.detector_index(&detectors[*at]))
            .any(|at| row[at] > 0.0 && row[at] >= SHINES * peak)
    };
    Some(ReadsLow {
        samples,
        looked_at,
        stains: stains
            .iter()
            .enumerate()
            .filter(|(at, _)| matrix.row(*at).is_some_and(shines))
            .map(|(_, stain)| stain.stain.clone())
            .collect(),
        detectors: order.iter().map(|at| detectors[*at].clone()).collect(),
    })
}

/// What to say about samples whose cells read below zero.
fn reads_low_note(found: &ReadsLow) -> String {
    let stains = match found.stains.as_slice() {
        [] => "The stains that shine there come".to_owned(),
        [one] => format!("{one} comes"),
        many => format!("{} come", many.join(", ")),
    };
    format!(
        "In {} of {} samples, part of the cells read below zero in {}, where even unstained cells give off light. The values are so in the files: unmixing did not cause it and FlowGo does not correct it. {stains} out too low in those cells, often below zero, and the median of a sample is off when many of its cells are among them.",
        found.samples.len(),
        found.looked_at,
        found.detectors.join(", "),
    )
}

/// What to say about light that no row explains.
fn unexplained_note(found: &UnexplainedLight, refused: &[WrongColor]) -> String {
    let most = found.detectors.first();
    if let Some(stain) = refused
        .iter()
        .find(|stain| stain.expected.is_some() && stain.expected.as_ref() == most)
    {
        return format!(
            "{} of {} samples carry light that no row of the matrix explains, most of it where {} shines. Until {} has a control that shows it, that light is shared out among the other stains, so their results are off in those samples too.",
            found.samples.len(),
            found.looked_at,
            stain.dye,
            stain.stain,
        );
    }
    format!(
        "{} of {} samples carry light that no row of the matrix explains, most of it in {}. It may be a dye that has no control here, such as a live/dead dye, or cells whose own glow the unstained controls do not show. Its light is shared out among the stains, so their results are off in those samples. If it is a dye, add samples that carry it alone as its controls and unmix again.",
        found.samples.len(),
        found.looked_at,
        found.detectors.first().map_or("no one detector", String::as_str),
    )
}

/// The stains `pooled` refused for their color, each with the samples that
/// would make better controls. Those are looked for among `samples`, with
/// `controls` as `analysis` read them.
fn wrong_colors(
    cache: &EventCache,
    picked: &[Picked],
    controls: &[Control],
    analysis: &Analysis,
    pooled: &Pooled,
    samples: &[Picked],
) -> Vec<WrongColor> {
    if pooled.refused.is_empty() {
        return Vec::new();
    }
    // A sample that cannot be read or lacks a detector is passed over.
    let mut ids = Vec::new();
    let mut others = Vec::new();
    if analysis.unstained.is_some() {
        for sample in samples {
            let turned_down = pooled
                .refused
                .iter()
                .any(|refused| refused.controls.iter().any(|at| picked[*at].id == sample.id));
            if turned_down {
                continue;
            }
            let Ok(file) = sample.open() else {
                continue;
            };
            let found = Channels::of(&file).detectors_of(&file);
            if !found
                .iter()
                .map(|d| &d.name)
                .eq(analysis.detectors.iter().map(|d| &d.name))
            {
                continue;
            }
            let opened = SourceId::of(&file)
                .ok()
                .and_then(|source| Control::open(cache, &file, source, sample.record.name.clone()).ok());
            if let Some(control) = opened {
                ids.push(sample.id);
                others.push(control);
            }
        }
    }
    pooled
        .refused
        .iter()
        .map(|refused| {
            let brighter = analysis
                .unstained
                .and_then(|at| {
                    quality::candidates(
                        &analysis.detectors,
                        &controls[at],
                        &others,
                        refused.dye,
                        &PoolOptions::default(),
                    )
                    .ok()
                })
                .unwrap_or_default();
            WrongColor {
                stain: refused.label.clone(),
                dye: refused.dye.name.to_owned(),
                detector: pooled.detectors[refused.peak].clone(),
                expected: refused.home.map(|at| pooled.detectors[at].clone()),
                controls: refused.controls.iter().map(|at| picked[*at].id).collect(),
                brighter: brighter.iter().take(BRIGHTER).map(|(at, _)| ids[*at]).collect(),
            }
        })
        .collect()
}

/// What to say about a stain that got no row for its color. `looked` tells
/// whether brighter samples were looked for.
fn wrong_color_note(found: &WrongColor, samples: &[Picked], looked: bool) -> String {
    let place = found
        .expected
        .as_ref()
        .map_or_else(|| "elsewhere".to_owned(), |detector| format!("in {detector}"));
    let names: Vec<&str> = found
        .brighter
        .iter()
        .filter_map(|id| samples.iter().find(|sample| sample.id == *id))
        .map(|sample| sample.record.name.as_str())
        .collect();
    let next = if !names.is_empty() {
        format!(
            "These samples show {} well: {}. If one carries no other stain, use it as the control and unmix again.",
            found.dye,
            names.join(", ")
        )
    } else if looked {
        format!(
            "None of the samples shows {} well enough, so take a brighter control from another plate or from beads.",
            found.dye
        )
    } else {
        "Take a brighter control.".to_owned()
    };
    format!(
        "{} has no result: its controls have the wrong color. They are brightest in {}, while {} shines {place}. They are probably too dim to show it, or are not that stain. {next}",
        found.stain, found.detector, found.dye,
    )
}

/// Says whose light was taken out of a stain's signature, and why.
fn borrowed_note(found: &Borrowed, pooled: &Pooled) -> String {
    let name = |at: usize| pooled.stains.get(at).map_or("", |stain| stain.label.as_str());
    let most = found
        .detectors
        .iter()
        .max_by(|a, b| (a.1 - a.2).total_cmp(&(b.1 - b.2)));
    let example = most.map_or_else(String::new, |(detector, before, after)| {
        format!(
            ", most in {}: from {:.1}% to {:.1}% of its brightest detector",
            pooled.detectors[*detector],
            100.0 * before,
            100.0 * after
        )
    });
    format!(
        "The controls of {stain} also carry {other}, whose light had gone into the signature of {stain}. FlowGo took it out, as the brightest cells of {stain} show too little light there{example}. Without that, {other} would read too low in very bright cells.",
        stain = name(found.stain),
        other = name(found.from),
    )
}

/// What the person should know about the stains, as sentences: a control
/// that is weak or poor, controls that were pooled or left out, and a stain
/// whose row looks much like another.
fn stain_notes(quality: &Quality) -> Vec<String> {
    let mut notes = Vec::new();
    for stain in &quality.stains {
        let why = stain
            .reasons
            .iter()
            .map(|reason| reason.trim_end_matches('.').to_lowercase())
            .collect::<Vec<_>>()
            .join("; ");
        match stain.grade.as_str() {
            "poor" => notes.push(format!(
                "The control for {} is poor: {why}. Its signature may carry something other than the stain, so its results are doubtful until a brighter single-stain control is used.",
                stain.stain
            )),
            "weak" => notes.push(format!(
                "The control for {} is weak: {why}. Check its results against a brighter control when you can.",
                stain.stain
            )),
            _ => {}
        }
        if stain.controls > 1 {
            // Those that show another stain's light, then the rest.
            let mut left_out: Vec<String> = stain
                .shows_only
                .iter()
                .map(|other| {
                    format!(
                        "{} {} only the light of {} and none of {}",
                        other.controls,
                        if other.controls == 1 { "shows" } else { "show" },
                        other.stain,
                        stain.stain
                    )
                })
                .collect();
            let other: usize = stain.shows_only.iter().map(|other| other.controls).sum();
            let left = stain.controls.saturating_sub(stain.used.len() + other);
            if left > 0 {
                left_out.push(format!(
                    "{left} {} left out for being weaker or of another shape",
                    if left == 1 { "was" } else { "were" }
                ));
            }
            notes.push(format!(
                "{}: {} of {} controls went into the signature{}",
                stain.stain,
                stain.used.len(),
                stain.controls,
                if left_out.is_empty() {
                    ".".to_owned()
                } else {
                    format!("; {}.", left_out.join("; "))
                }
            ));
        }
        if let (Some(factor), Some(nearest)) = (stain.spread_factor, &stain.nearest)
            && factor >= WIDE
        {
            notes.push(format!(
                "{} looks much like {nearest} (similarity {:.2}), which makes its results {factor:.1} times as wide as they would be alone.",
                stain.stain,
                stain.similarity.unwrap_or(f64::NAN)
            ));
        }
    }
    notes
}

impl Session {
    /// The fluorescence detectors of the first of `samples` that is in the
    /// workspace, and the method that suits its instrument.
    pub fn comp_channels(&self, arguments: &ChannelArgs) -> Result<ChannelReply, AppError> {
        let picked = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            arguments
                .samples
                .iter()
                .find_map(|sample| Picked::of(open, *sample).ok())
                .ok_or_else(|| AppError::not_found("None of these samples is in the workspace."))?
        };
        let file = picked.open()?;
        let detectors = Channels::of(&file).detectors_of(&file);
        let cytometer = picked.record.cytometer().map(str::to_owned);
        let spectral =
            cytometer.as_deref().is_some_and(named_spectral) || detectors.len() >= SPECTRAL_DETECTORS;
        Ok(ChannelReply {
            detectors: detector_rows(&detectors),
            method: if spectral {
                Method::Spectral
            } else {
                Method::Compensation
            },
            cytometer,
        })
    }

    /// Builds a matrix from control samples without storing anything.
    ///
    /// A control that cannot be used does not stop the others: it comes
    /// back with the reason. When no matrix can be built at all, the reply
    /// says why and still shows every control.
    pub fn comp_run(&self, arguments: &RunArgs) -> Result<Preview, AppError> {
        if arguments.controls.is_empty() {
            return Err(AppError::invalid("Pick at least one control sample."));
        }
        let picked: Vec<Picked> = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            let mut seen = HashSet::new();
            arguments
                .controls
                .iter()
                .map(|control| {
                    let picked = Picked::of(open, control.sample)?;
                    if seen.insert(control.sample) {
                        Ok(picked)
                    } else {
                        Err(AppError::invalid(format!(
                            "{} is listed twice among the controls.",
                            picked.record.name
                        )))
                    }
                })
                .collect::<Result<_, _>>()?
        };

        // The samples the matrix is for, without those that are gone.
        let mut samples: Vec<Picked> = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            arguments
                .samples
                .iter()
                .filter_map(|sample| Picked::of(open, *sample).ok())
                .collect()
        };

        // The files are read without the lock, so the interface can go on
        // asking for the workspace's state.
        let cache = self.cache()?;
        let mut files = Vec::with_capacity(picked.len());
        let mut controls = Vec::with_capacity(picked.len());
        let mut detectors: Vec<Detector> = Vec::new();
        for (sample, spec) in picked.iter().zip(&arguments.controls) {
            let file = sample.open()?;
            let found = Channels::of(&file).detectors_of(&file);
            let same = |a: &[Detector], b: &[Detector]| {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.name == b.name)
            };
            if files.is_empty() {
                detectors = found;
            } else if !same(&detectors, &found) {
                return Err(AppError::invalid(format!(
                    "{} was recorded with other detectors than {}. The controls of one matrix must share their detectors.",
                    sample.record.name, picked[0].record.name
                )));
            }
            let source = SourceId::of(&file)?;
            let mut control =
                Control::open(&cache, &file, source, sample.record.name.clone()).map_err(|e| match e {
                    CompError::Mismatch(_) => {
                        AppError::invalid(format!("{} has no fluorescence detectors.", sample.record.name))
                    }
                    other => comp_error(&other),
                })?;
            control.role = match spec.usage {
                ControlUse::Unstained => Role::Unstained,
                ControlUse::Stain => Role::Stain,
                ControlUse::Auto => Role::Auto,
            };
            if spec.usage != ControlUse::Unstained {
                control.label = text(spec.stain.as_ref());
                if let Some(name) = text(spec.detector.as_ref()) {
                    let at = detectors.iter().position(|d| d.name == name).ok_or_else(|| {
                        AppError::invalid(format!("{} has no detector named {name}.", sample.record.name))
                    })?;
                    control.primary = Some(at);
                }
            }
            controls.push(control);
            files.push(file);
        }

        let analysis =
            auto::analyze(&detectors, &controls, &AutoOptions::default()).map_err(|e| comp_error(&e))?;
        let mut pooled = quality::pool(&analysis, &PoolOptions::default());
        let mut notes = Vec::new();

        let mut model = None;
        let mut unstained = None;
        let mut autofluorescence = None;
        if arguments.autofluorescence && arguments.method == Method::Spectral {
            let names: Vec<String> = detectors.iter().map(|d| d.name.clone()).collect();
            let mut events = UnstainedEvents::new(&names).map_err(|e| comp_error(&e))?;
            for (file, report) in files.iter().zip(&analysis.controls) {
                if matches!(report.outcome, Outcome::Unstained { .. }) {
                    events
                        .push_file(file, Some(&report.gated))
                        .map_err(|e| comp_error(&e))?;
                }
            }
            if events.is_empty() {
                notes.push(
                    "Autofluorescence was not removed: it is found in an unstained control, and none of the controls is one."
                        .to_owned(),
                );
            } else {
                match AfModel::discover(&events, &AfOptions::default()) {
                    Ok(found) => {
                        autofluorescence = Some(AfReport {
                            signatures: found
                                .signatures()
                                .iter()
                                .map(|signature| AfRow {
                                    label: signature.label.clone(),
                                    signal: signature.signal.clone(),
                                    events: signature.events,
                                    brightness: signature.brightness,
                                })
                                .collect(),
                            events: events.len() as u64,
                            explained: found.explained(),
                        });
                        let (beyond, missing) = quality::pool_beyond_glow(
                            &analysis,
                            &controls,
                            &events,
                            &found,
                            &PoolOptions::default(),
                            &CarriedOptions::default(),
                        )
                        .map_err(|e| comp_error(&e))?;
                        pooled = beyond;
                        let borrowed = borrowed::give_back(&mut pooled, &analysis, &controls)
                            .map_err(|e| comp_error(&e))?;
                        notes.extend(borrowed.iter().map(|found| borrowed_note(found, &pooled)));
                        notes.extend(missing.iter().map(|(stain, why)| {
                            format!("{stain} could not be found by its color either: {why}.")
                        }));
                        model = Some(found);
                        unstained = Some(events);
                    }
                    Err(e) => notes.push(format!("Autofluorescence was not removed: {}", reason(&e))),
                }
            }
        } else if arguments.autofluorescence {
            notes.push(
                "Autofluorescence is removed by spectral unmixing only: a compensation matrix has one detector per stain and no room for it."
                    .to_owned(),
            );
        }

        if model.is_none() && arguments.method == Method::Spectral {
            notes.extend(pooled.too_dim(&analysis, &controls).iter().map(|stain| {
                format!(
                    "{stain} has no signature to rely on: its controls are hardly brighter than the unstained one. FlowGo can look for it by its color when an unstained control is given and autofluorescence is removed."
                )
            }));
        }
        let rows = control_rows(&picked, &analysis, &pooled);
        // The unstained controls are what the samples are held against.
        samples.retain(|sample| {
            !picked.iter().zip(&analysis.controls).any(|(control, report)| {
                control.id == sample.id && matches!(report.outcome, Outcome::Unstained { .. })
            })
        });

        let wrong_color = wrong_colors(&cache, &picked, &controls, &analysis, &pooled, &samples);
        let looked = analysis.unstained.is_some() && !samples.is_empty();
        let refusals: Vec<String> = wrong_color
            .iter()
            .map(|found| wrong_color_note(found, &samples, looked))
            .collect();

        let name = text(arguments.name.as_ref()).unwrap_or_else(|| {
            match arguments.method {
                Method::Compensation => "Compensation",
                Method::Spectral => "Unmixing",
            }
            .to_owned()
        });
        let built = if pooled.stains.is_empty() && !refusals.is_empty() {
            Err(refusals.join(" "))
        } else if pooled.stains.is_empty() {
            Err(
                "None of the controls carries a stain that could be used, so there is no matrix to build."
                    .to_owned(),
            )
        } else {
            let options = BuildOptions::default();
            match arguments.method {
                Method::Compensation => pooled.compensation(&name, options),
                Method::Spectral => {
                    let glow = model.as_ref().map(AfModel::rows).unwrap_or_default();
                    pooled.spectral(&name, &glow, options)
                }
            }
            .map_err(|e| reason(&e))
        };
        let (matrix, problem, quality) = match built {
            Ok(matrix) => {
                // A check that cannot be made is left out; it is no reason
                // to withhold the matrix.
                let background = quality::background(&matrix, &analysis, &controls).ok().flatten();
                let mut quality = quality_of(
                    &picked,
                    &pooled,
                    &matrix,
                    background.as_ref(),
                    autofluorescence.as_ref(),
                );
                quality.wrong_color.clone_from(&wrong_color);
                notes.extend(stain_notes(&quality));
                if matrix.spectral && !samples.is_empty() {
                    if let Some(unstained) = &unstained {
                        if let Ok(checks) = check_samples(&matrix, unstained, &samples, &quality.stains) {
                            if let Some(found) = &checks.reads_low {
                                notes.insert(0, reads_low_note(found));
                            }
                            if let Some(found) = &checks.unexplained {
                                notes.insert(0, unexplained_note(found, &wrong_color));
                            }
                            quality.samples_checked = Some(checks.looked_at);
                            quality.unexplained = checks.unexplained;
                            quality.reads_low = checks.reads_low;
                        }
                    } else {
                        notes.push(
                            "The samples were not checked for light that no row of the matrix explains, such as that of a dye without a control, or for detectors that read below zero. That takes an unstained control, with autofluorescence removed."
                                .to_owned(),
                        );
                    }
                }
                // First of all: a stain the person asked for is missing.
                notes.splice(0..0, refusals);
                (Some(MatrixSpec::of(&matrix)), None, Some(quality))
            }
            Err(problem) => (None, Some(problem), None),
        };
        Ok(Preview {
            method: arguments.method,
            detectors: detector_rows(&detectors),
            controls: rows,
            autofluorescence,
            matrix,
            problem,
            notes,
            quality,
            wrong_color,
        })
    }

    /// Stores a matrix and gives it to samples, as one step of undo.
    ///
    /// A sample that lacks the matrix's detectors is left out and reported.
    /// When samples were named and none of them fits, nothing is stored.
    pub fn comp_apply(&self, arguments: ApplyArgs) -> Result<CompReport, AppError> {
        let matrix = arguments.matrix.matrix()?;
        let setup = serde_json::to_vec(&arguments.setup)?;
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let (fits, left_out) = fitting(open, &arguments.samples, &matrix);
        if fits.is_empty() && !arguments.samples.is_empty() {
            return Err(AppError::invalid(format!(
                "None of the chosen samples can use the matrix. {}",
                left_out.first().map_or("", |first| first.reason.as_str())
            )));
        }
        if arguments.hold
            && let Some(held) = lost(open, &fits, Some(&matrix))?
        {
            return held_report(open, held, left_out);
        }
        let command = StoreMatrix {
            matrix,
            setup,
            trees: fits.iter().map(u64::to_string).collect(),
        };
        let step = run(open, |file| file.execute(&command))?;
        comp_report(open, step, fits, left_out)
    }

    /// Gives a stored matrix to samples, or takes their matrix away, as one
    /// step of undo.
    pub fn comp_assign(&self, arguments: &AssignArgs) -> Result<CompReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let (fits, left_out, label) = match arguments.matrix {
            Some(id) => {
                let matrix = open
                    .model
                    .matrix(MatrixId(id))
                    .ok_or_else(|| AppError::not_found(format!("The workspace has no matrix {id}.")))?;
                let (fits, left_out) = fitting(open, &arguments.samples, matrix);
                // A sample that has the matrix already is not a change.
                let fits: Vec<u64> = fits
                    .into_iter()
                    .filter(|sample| open.model.matrix_of(&sample.to_string()) != Some(MatrixId(id)))
                    .collect();
                let label = format!(
                    "Apply matrix {} to {}",
                    matrix.name,
                    if fits.len() == 1 {
                        "1 sample".to_owned()
                    } else {
                        format!("{} samples", fits.len())
                    }
                );
                (fits, left_out, label)
            }
            None => {
                let mut seen = HashSet::new();
                let fits: Vec<u64> = arguments
                    .samples
                    .iter()
                    .copied()
                    .filter(|sample| seen.insert(*sample))
                    .filter(|sample| open.model.matrix_of(&sample.to_string()).is_some())
                    .collect();
                let label = if fits.len() == 1 {
                    "Remove the matrix from 1 sample".to_owned()
                } else {
                    format!("Remove the matrix from {} samples", fits.len())
                };
                (fits, Vec::new(), label)
            }
        };
        if arguments.hold {
            let matrix = arguments.matrix.and_then(|id| open.model.matrix(MatrixId(id)));
            if let Some(held) = lost(open, &fits, matrix)? {
                return held_report(open, held, left_out);
            }
        }
        let step = if fits.is_empty() {
            None
        } else {
            let commands: Vec<Box<dyn Command + Send>> = fits
                .iter()
                .map(|sample| {
                    Box::new(AssignMatrix {
                        tree: sample.to_string(),
                        matrix: arguments.matrix.map(MatrixId),
                    }) as Box<dyn Command + Send>
                })
                .collect();
            let batch = Batch::new(label, commands);
            run(open, |file| file.execute(&batch))?
        };
        let assigned = if step.is_some() { fits } else { Vec::new() };
        comp_report(open, step, assigned, left_out)
    }

    /// Deletes a stored matrix, as one step of undo. The samples that used
    /// it are left without one.
    pub fn comp_remove(&self, arguments: &RemoveArgs) -> Result<CompReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let id = MatrixId(arguments.id);
        let name = open
            .model
            .matrix(id)
            .map(|matrix| matrix.name.clone())
            .ok_or_else(|| AppError::not_found(format!("The workspace has no matrix {}.", id.0)))?;
        let users = samples_of(open, id);
        if arguments.hold
            && let Some(held) = lost(open, &users, None)?
        {
            return held_report(open, held, Vec::new());
        }
        let step = run(open, |file| file.execute(&DropMatrix { id, name }))?;
        comp_report(open, step, users, Vec::new())
    }

    /// The stored matrices, in the order they were stored.
    pub fn comp_list(&self) -> Result<Vec<MatrixRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(open
            .model
            .matrices()
            .map(|(id, matrix)| MatrixRow {
                id: id.0,
                name: matrix.name.clone(),
                spectral: matrix.spectral,
                outputs: matrix
                    .outputs()
                    .iter()
                    .map(|output| output.label.clone().unwrap_or_else(|| output.detector.clone()))
                    .collect(),
                detectors: matrix.detectors().len(),
                samples: samples_of(open, id),
            })
            .collect())
    }

    /// One stored matrix with its values and what it was made from.
    pub fn comp_get(&self, arguments: &MatrixArgs) -> Result<StoredMatrix, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let id = MatrixId(arguments.id);
        let matrix = open
            .model
            .matrix(id)
            .ok_or_else(|| AppError::not_found(format!("The workspace has no matrix {}.", id.0)))?;
        // A record this FlowGo cannot read is the same as none: the matrix
        // itself is whole.
        let setup = open
            .file
            .get(SETUP_KIND, &matrix_key(id))?
            .and_then(|bytes| serde_json::from_slice::<Setup>(&bytes).ok());
        Ok(StoredMatrix {
            id: id.0,
            matrix: MatrixSpec::of(matrix),
            samples: samples_of(open, id),
            setup,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragments_become_sentences() {
        assert_eq!(sentence("too few events"), "Too few events.");
        assert_eq!(sentence("Already one."), "Already one.");
        assert_eq!(sentence("  "), "");
    }

    #[test]
    fn spectra_are_scaled_to_their_peak() {
        assert_eq!(
            peak_scaled([2.0, 4.0, -1.0].into_iter()),
            Some(vec![0.5, 1.0, 0.0])
        );
        assert_eq!(peak_scaled([0.0, -3.0].into_iter()), None);
        assert_eq!(peak_scaled(std::iter::empty()), None);
    }

    #[test]
    fn spectral_instruments_are_told_by_name() {
        assert!(named_spectral("BD FACSDiscover A8"));
        assert!(named_spectral("Cytek Aurora"));
        assert!(!named_spectral("ZE5"));
    }
}
