//! High-dimensional tools on a population: t-SNE, UMAP and FlowSOM.
//!
//! `embed.run` reads chosen parameters of a population's events, on the
//! scales they are shown on (compensated, then transformed, as FlowJo feeds
//! its tSNE and UMAP platforms), and runs one of the engines:
//! `flowgo_dimred::tsne`, `flowgo_dimred::umap` or
//! `flowgo_cluster::FlowSom`. The results become new parameters of the
//! sample, `TSNE_X` and `TSNE_Y`, `UMAP_1` and `UMAP_2`, or
//! `FlowSOM_metacluster` and `FlowSOM_node`, which can be plotted, gated,
//! given a scale and used in statistics like any other. Events that were not
//! in the run, outside the population or left out by downsampling, have no
//! value (NaN), so they fall in no gate and on no plot.
//!
//! Each run is one object of kind [`EMBEDDING_KIND`] in the workspace file,
//! so it is a step of undo. The record holds the settings and the seed, not
//! the values: those are cache columns, filed under a hash of the settings
//! and of the input columns and their scales. A changed matrix or scale
//! therefore gives new values, and when the cache no longer holds them they
//! are computed again from the record, which gives the same numbers, since
//! every engine repeats exactly for a seed. Not checked against FlowJo:
//! editing a gate above the run's population does not run it again; a run
//! of the same settings with the gates as they now are does.
//!
//! A plugin (`flowgo_plugin`) runs the same way, as `"method": "plugin"`:
//! FlowGo hands the population's events to the plugin's own process and
//! files what it gives back as the parameters its manifest declares. A
//! plugin that crashes, hangs or writes bad results fails its run and
//! nothing else. Plugins live one per folder in the plugins folder
//! (`plugins.list` names it).
//!
//! Measurements of a sample's cell images are filed the same way, as
//! `"method": "images"` (`images.measure`, module `image_measure`). They have
//! no input parameters: their values come from the image files, which are
//! read again when the cache no longer holds the values.
//!
//! One run goes at a time. `embed.status` tells the interface how far it
//! is, and `embed.cancel` stops it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use flowgo_analysis::CacheSource;
use flowgo_cache::{Column, ColumnKey, EventCache, ValueType};
use flowgo_cluster::{Events, FlowSom, FlowSomOptions};
use flowgo_dimred::{TsneSettings, UmapSettings};
use flowgo_gate::{CHUNK_EVENTS, EventMask, EventSource, GatingTree, ParameterId, PopulationId, Rule, Scale};
use flowgo_journal::Step;
use serde::{Deserialize, Serialize};

use crate::analysis::{Sampled, gate_report};
use crate::error::AppError;
use crate::gating::GateReport;
use crate::image_measure::ImageMethod;
use crate::plot::{read_error, selected};
use crate::session::{Open, Session, run};

/// The kind of a stored run. The object id is a number.
pub const EMBEDDING_KIND: &str = "embedding";

/// The most runs one sample can hold.
const MAX_PER_SAMPLE: usize = 50;
/// The most input parameters of a run.
const MAX_INPUTS: usize = 200;
/// Events a t-SNE or UMAP run maps unless told otherwise; more are
/// downsampled to this many.
const DEFAULT_EVENTS: u64 = 20_000;
/// The most events a t-SNE or UMAP run may map.
const MAX_MAP_EVENTS: u64 = 1_000_000;

/// A tool and its settings. Every field left out takes FlowJo's default,
/// or the engine's where FlowJo shows none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum Method {
    /// t-SNE (`flowgo_dimred::tsne`).
    Tsne {
        /// Maximum iterations, 300 to 3000. Default 1000.
        #[serde(default = "default_iterations")]
        iterations: usize,
        /// Perplexity, 2 to 100. Default 30.
        #[serde(default = "default_perplexity")]
        perplexity: f64,
        /// Learning rate; none picks the engine's rule.
        #[serde(default)]
        learning_rate: Option<f64>,
        /// opt-SNE stopping. Default on.
        #[serde(default = "yes")]
        opt_sne: bool,
    },
    /// UMAP (`flowgo_dimred::umap`).
    Umap {
        /// Nearest neighbours. Default 15.
        #[serde(default = "default_neighbors")]
        neighbors: usize,
        /// Minimum distance. Default 0.5.
        #[serde(default = "default_min_dist")]
        min_dist: f64,
        /// Parameters made, 2 or more. Default 2.
        #[serde(default = "default_components")]
        components: usize,
    },
    /// FlowSOM (`flowgo_cluster::FlowSom`).
    Flowsom {
        /// Grid width. Default 10.
        #[serde(default = "default_grid")]
        xdim: usize,
        /// Grid height. Default 10.
        #[serde(default = "default_grid")]
        ydim: usize,
        /// Metaclusters. Default 10.
        #[serde(default = "default_metaclusters")]
        metaclusters: usize,
        /// Training passes over the events. Default 10.
        #[serde(default = "default_grid")]
        passes: usize,
    },
    /// A plugin (`flowgo_plugin`), run in its own process.
    Plugin {
        /// The plugin's id: its folder's name in the plugins folder.
        plugin: String,
        /// Its settings, by name. Left out: the plugin's defaults.
        #[serde(default)]
        options: BTreeMap<String, String>,
    },
    /// Measurements of the sample's cell images (`images.measure`).
    Images(ImageMethod),
}

fn default_iterations() -> usize {
    1000
}
fn default_perplexity() -> f64 {
    30.0
}
fn yes() -> bool {
    true
}
fn default_neighbors() -> usize {
    15
}
fn default_min_dist() -> f64 {
    0.5
}
fn default_components() -> usize {
    2
}
fn default_grid() -> usize {
    10
}
fn default_metaclusters() -> usize {
    10
}

impl Method {
    /// The tool's name, as messages and the undo list show it.
    fn title(&self) -> String {
        match self {
            Method::Tsne { .. } => "t-SNE".into(),
            Method::Umap { .. } => "UMAP".into(),
            Method::Flowsom { .. } => "FlowSOM".into(),
            Method::Plugin { plugin, .. } => format!("plugin {plugin}"),
            Method::Images(_) => "cell image measurement".into(),
        }
    }

    /// The names of the parameters it makes, before any suffix.
    fn output_names(&self) -> Vec<String> {
        match self {
            Method::Tsne { .. } => vec![flowgo_dimred::TSNE_X.into(), flowgo_dimred::TSNE_Y.into()],
            Method::Umap { components, .. } => (0..*components).map(flowgo_dimred::umap_name).collect(),
            Method::Flowsom { .. } => vec!["FlowSOM_metacluster".into(), "FlowSOM_node".into()],
            Method::Plugin { .. } | Method::Images(_) => Vec::new(),
        }
    }

    /// Whether it maps a downsample by default rather than every event.
    fn downsamples(&self) -> bool {
        !matches!(
            self,
            Method::Flowsom { .. } | Method::Plugin { .. } | Method::Images(_)
        )
    }

    fn check(&self) -> Result<(), AppError> {
        let fine = match self {
            Method::Tsne {
                iterations,
                perplexity,
                learning_rate,
                ..
            } => {
                (300..=3000).contains(iterations)
                    && (2.0..=100.0).contains(perplexity)
                    && learning_rate.is_none_or(|r| r.is_finite() && r > 0.0)
            }
            Method::Umap {
                neighbors,
                min_dist,
                components,
            } => {
                (2..=200).contains(neighbors)
                    && min_dist.is_finite()
                    && *min_dist >= 0.0
                    && *min_dist <= 1.0
                    && (2..=flowgo_dimred::UMAP_MAX_COMPONENTS).contains(components)
            }
            Method::Flowsom {
                xdim,
                ydim,
                metaclusters,
                passes,
            } => {
                (2..=100).contains(xdim)
                    && (2..=100).contains(ydim)
                    && (2..=xdim * ydim).contains(metaclusters)
                    && (1..=1000).contains(passes)
            }
            Method::Plugin { plugin, options } => {
                !plugin.is_empty() && plugin.len() <= 128 && options.len() <= flowgo_plugin::MAX_OPTIONS
            }
            // Checked against the images themselves before the run.
            Method::Images(_) => true,
        };
        if fine {
            Ok(())
        } else {
            Err(AppError::invalid(format!(
                "These {} settings are out of range.",
                self.title()
            )))
        }
    }
}

/// What a run is: everything its values depend on but the events. Its
/// bytes are part of the cache key of the values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbedSpec {
    /// The tool and its settings.
    #[serde(flatten)]
    pub method: Method,
    /// The population, or none for every event.
    pub population: Option<u64>,
    /// The input parameters, by name.
    pub inputs: Vec<String>,
    /// The most events mapped; more are downsampled. None: every event.
    pub events: Option<u64>,
    /// The seed of every random choice.
    pub seed: u64,
}

/// One parameter a run made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputRecord {
    /// Its name on the sample.
    pub name: String,
    /// The low end of its default linear axis.
    pub min: f64,
    /// The high end of its default linear axis.
    pub max: f64,
}

/// A run as the workspace file stores it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddingRecord {
    /// The record's version: 1.
    pub v: u32,
    /// The sample.
    pub sample: u64,
    /// The run.
    pub spec: EmbedSpec,
    /// The parameters it made.
    pub outputs: Vec<OutputRecord>,
    /// Events that went into it.
    pub used: u64,
    /// One line on how it went, such as the iterations run.
    pub summary: String,
}

/// The arguments of `embed.run`.
#[derive(Debug, Clone, Deserialize)]
pub struct RunArgs {
    /// The sample.
    pub sample: u64,
    /// The population, or none for every event.
    #[serde(default)]
    pub population: Option<u64>,
    /// The input parameters, by their positions in the sample.
    pub parameters: Vec<usize>,
    /// The tool and its settings.
    #[serde(flatten)]
    pub method: Method,
    /// The most events mapped. Default 20,000 for t-SNE and UMAP, every
    /// event for FlowSOM.
    #[serde(default)]
    pub events: Option<u64>,
    /// The seed. Default 1.
    #[serde(default)]
    pub seed: Option<u64>,
}

/// Names one run.
#[derive(Debug, Clone, Deserialize)]
pub struct EmbedArgs {
    /// The run's id.
    pub id: u64,
}

/// Names a sample, or none for every sample.
#[derive(Debug, Clone, Deserialize)]
pub struct ListArgs {
    /// The sample.
    #[serde(default)]
    pub sample: Option<u64>,
}

/// One run, for the interface.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EmbedRow {
    /// Its id.
    pub id: u64,
    /// The stored record.
    #[serde(flatten)]
    pub record: EmbeddingRecord,
}

/// The answer of `embed.run`.
#[derive(Debug, Clone, Serialize)]
pub struct RunReport {
    /// The new run's id.
    pub id: u64,
    /// The run.
    pub record: EmbeddingRecord,
    /// The workspace after it.
    pub report: GateReport,
}

/// One installed plugin, for the interface.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PluginRow {
    /// Its id, as `embed.run` takes it.
    pub id: String,
    /// Its manifest.
    #[serde(flatten)]
    pub manifest: flowgo_plugin::Manifest,
}

/// The answer of `plugins.list`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PluginList {
    /// The folder plugins are installed in.
    pub folder: String,
    /// The plugins that loaded.
    pub plugins: Vec<PluginRow>,
    /// The ones that did not, and why.
    pub broken: Vec<flowgo_plugin::Broken>,
}

/// How far the run in progress is.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EmbedStatus {
    /// Whether a run is going.
    pub running: bool,
    /// Its tool.
    pub method: String,
    /// What it is doing.
    pub phase: String,
    /// Steps done.
    pub step: u64,
    /// Steps it may take; 0 when unknown.
    pub of: u64,
}

/// The run in progress, shared by the commands that start, watch and stop
/// it.
#[derive(Debug, Default)]
pub(crate) struct Jobs {
    status: Mutex<EmbedStatus>,
    cancel: AtomicBool,
}

impl Jobs {
    pub(crate) fn set(&self, phase: &str, step: u64, of: u64) {
        let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        status.phase = phase.to_owned();
        status.step = step;
        status.of = of;
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// Marks the run as over however it ends.
struct Running<'a>(Option<&'a Jobs>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        if let Some(jobs) = self.0 {
            *jobs.status.lock().unwrap_or_else(PoisonError::into_inner) = EmbedStatus::default();
        }
    }
}

/// Every run of the workspace, by id.
pub(crate) fn stored(open: &Open) -> Result<BTreeMap<u64, EmbeddingRecord>, AppError> {
    let mut found = BTreeMap::new();
    let mut bad = None;
    open.file.for_each(EMBEDDING_KIND, |id, bytes| {
        match (
            id.parse::<u64>(),
            serde_json::from_slice::<EmbeddingRecord>(bytes),
        ) {
            (Ok(id), Ok(record)) => {
                found.insert(id, record);
            }
            _ => bad = Some(id.to_owned()),
        }
    })?;
    match bad {
        Some(id) => Err(AppError::new(
            "damaged",
            format!("The workspace holds a t-SNE, UMAP or FlowSOM run {id} that this FlowGo cannot read."),
        )),
        None => Ok(found),
    }
}

/// A run fitted to its sample.
#[derive(Debug, Clone)]
pub(crate) struct SampleEmbedding {
    pub(crate) record: EmbeddingRecord,
    /// The input parameters' positions.
    pub(crate) inputs: Vec<ParameterId>,
    /// The position of its first output.
    pub(crate) start: usize,
}

impl SampleEmbedding {
    pub(crate) fn outputs(&self) -> std::ops::Range<usize> {
        self.start..self.start + self.record.outputs.len()
    }
}

/// The runs of `sample` whose inputs it has, in the order they were made.
/// Their output names are added to `names`, so a run may use the results
/// of one before it.
pub(crate) fn for_sample(
    records: &BTreeMap<u64, EmbeddingRecord>,
    sample: u64,
    names: &mut Vec<String>,
) -> Vec<SampleEmbedding> {
    let mut fitted = Vec::new();
    for record in records.values().filter(|r| r.sample == sample) {
        let inputs: Option<Vec<ParameterId>> = record
            .spec
            .inputs
            .iter()
            .map(|name| names.iter().position(|n| n == name))
            .collect();
        let Some(inputs) = inputs else { continue };
        if record.outputs.iter().any(|o| names.contains(&o.name)) {
            continue;
        }
        let start = names.len();
        names.extend(record.outputs.iter().map(|o| o.name.clone()));
        fitted.push(SampleEmbedding {
            record: record.clone(),
            inputs,
            start,
        });
    }
    fitted
}

/// The populations `id` needs, its parents and the operands of boolean
/// rules, as a tree of their own.
fn lineage(tree: &GatingTree, id: PopulationId) -> Result<GatingTree, AppError> {
    let mut wanted = BTreeSet::new();
    let mut stack = vec![id];
    while let Some(next) = stack.pop() {
        if !wanted.insert(next.0) {
            continue;
        }
        let population = tree.get(next).ok_or_else(|| {
            AppError::not_found(format!(
                "Population {} cannot be evaluated on this sample.",
                next.0
            ))
        })?;
        stack.extend(population.parent);
        match &population.rule {
            Rule::Gate(_) => {}
            Rule::Not(other) => stack.push(*other),
            Rule::And(others) | Rule::Or(others) => stack.extend(others.iter().copied()),
        }
    }
    let mut sub = GatingTree::new();
    for population in tree.populations() {
        if wanted.contains(&population.id.0) {
            sub.insert(population.clone())
                .map_err(|e| AppError::internal(e.to_string()))?;
        }
    }
    Ok(sub)
}

/// FNV-1a over 128 bits, as the derived columns are keyed.
struct Fnv(u128);

impl Fnv {
    fn new(domain: &[u8]) -> Fnv {
        let mut hash = Fnv(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d);
        hash.feed(domain);
        hash
    }

    fn feed(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u128::from(*byte)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
    }
}

/// The cache key of every output of a run on these inputs.
fn output_keys(
    spec: &EmbedSpec,
    outputs: usize,
    source: &CacheSource,
    inputs: &[ParameterId],
    scales: &[Scale],
) -> Result<Vec<ColumnKey>, AppError> {
    let mut hash = Fnv::new(b"flowgo embedding v1 f32\0");
    hash.feed(&serde_json::to_vec(spec)?);
    for (input, scale) in inputs.iter().zip(scales) {
        hash.feed(&source.fingerprint(*input).to_le_bytes());
        hash.feed(format!("{:?}", scale.settings()).as_bytes());
    }
    Ok((0..outputs as u64)
        .map(|at| {
            let mut one = Fnv(hash.0);
            one.feed(&at.to_le_bytes());
            ColumnKey::Derived(one.0)
        })
        .collect())
}

/// The events a run reads: their numbers and their values, row by row,
/// each on its axis's scale as a position from 0 to 1.
struct Gathered {
    events: Vec<u64>,
    values: Vec<f32>,
}

fn gather(
    source: &mut CacheSource,
    mask: Option<&EventMask>,
    inputs: &[ParameterId],
    scales: Option<&[Scale]>,
    target: Option<u64>,
    seed: u64,
    jobs: &Jobs,
) -> Result<Gathered, AppError> {
    let total = source.event_count();
    let in_population = mask.map_or(total, EventMask::count);
    let keep = match target {
        Some(target) if target < in_population => {
            let n = usize::try_from(in_population).map_err(|_| AppError::invalid("Too many events."))?;
            let n = n.min(u32::MAX as usize);
            Some(flowgo_dimred::downsample(n, target as usize, seed))
        }
        _ => None,
    };
    let wanted = keep.as_ref().map_or(in_population, |k| k.len() as u64);
    let dims = inputs.len();
    let mut gathered = Gathered {
        events: Vec::with_capacity(wanted as usize),
        values: Vec::with_capacity(wanted as usize * dims),
    };
    let mut blocks = vec![vec![0.0; CHUNK_EVENTS]; dims];
    let (mut ordinal, mut next) = (0_u64, 0_usize);
    let mut first = 0_u64;
    while first < total {
        if jobs.cancelled() {
            return Err(cancelled());
        }
        jobs.set("Reading events", first, total);
        let len = (total - first).min(CHUNK_EVENTS as u64) as usize;
        for (block, input) in blocks.iter_mut().zip(inputs) {
            source
                .read(*input, first, &mut block[..len])
                .map_err(|e| read_error(&e))?;
        }
        selected(mask, first as usize, len, |place| {
            let take = match &keep {
                None => true,
                Some(keep) => {
                    let take = keep.get(next).is_some_and(|k| u64::from(*k) == ordinal);
                    if take {
                        next += 1;
                    }
                    take
                }
            };
            ordinal += 1;
            if take {
                gathered.events.push(first + place as u64);
                let Some(scales) = scales else {
                    gathered
                        .values
                        .extend(blocks.iter().map(|block| block[place] as f32));
                    return;
                };
                for (block, scale) in blocks.iter().zip(scales) {
                    let at = scale.position(block[place]);
                    gathered.values.push(if at.is_finite() {
                        at.clamp(-1.0, 2.0) as f32
                    } else {
                        0.0
                    });
                }
            }
        });
        first += len as u64;
    }
    Ok(gathered)
}

pub(crate) fn cancelled() -> AppError {
    AppError::new("cancelled", "The run was stopped.")
}

/// What an engine made: per output, a value for each gathered event.
pub(crate) struct Made {
    pub(crate) outputs: Vec<Vec<f32>>,
    pub(crate) summary: String,
    /// Events that went in, when they are not all that were gathered.
    pub(crate) used: Option<u64>,
}

/// A plugin ready to run: where it is, where it works, and its inputs'
/// names.
struct PluginRun<'a> {
    installed: flowgo_plugin::Installed,
    work: std::path::PathBuf,
    names: &'a [String],
}

fn run_method(
    method: &Method,
    gathered: &Gathered,
    dims: usize,
    seed: u64,
    plugin: Option<&PluginRun<'_>>,
    jobs: &Jobs,
) -> Result<Made, AppError> {
    let n = gathered.events.len();
    let failed = |e: &dyn std::fmt::Display| {
        if jobs.cancelled() {
            cancelled()
        } else {
            AppError::invalid(format!("No {}: {e}.", method.title()))
        }
    };
    match method {
        Method::Images(_) => Err(AppError::internal("Cell images are not measured here.")),
        Method::Tsne {
            iterations,
            perplexity,
            learning_rate,
            opt_sne,
        } => {
            let settings = TsneSettings {
                iterations: *iterations,
                perplexity: *perplexity,
                learning_rate: *learning_rate,
                opt_sne: *opt_sne,
                seed,
                ..TsneSettings::default()
            };
            jobs.set("Finding neighbours", 0, 0);
            let map = flowgo_dimred::tsne(&gathered.values, dims, &settings, |p| {
                jobs.set("Mapping", p.iteration as u64, p.max_iterations as u64);
                !jobs.cancelled()
            })
            .map_err(|e| failed(&e))?;
            Ok(Made {
                outputs: vec![
                    map.coords.iter().map(|c| c[0]).collect(),
                    map.coords.iter().map(|c| c[1]).collect(),
                ],
                summary: format!(
                    "{n} events, {} iterations, KL divergence {:.3}",
                    map.iterations, map.kl_divergence
                ),
                used: None,
            })
        }
        Method::Umap {
            neighbors,
            min_dist,
            components,
        } => {
            let settings = UmapSettings {
                neighbors: *neighbors,
                min_dist: *min_dist,
                spread: 1.0_f64.max(*min_dist),
                components: *components,
                seed,
                ..UmapSettings::default()
            };
            jobs.set("Finding neighbours", 0, 0);
            let map = flowgo_dimred::umap(&gathered.values, dims, &settings, |p| {
                jobs.set("Mapping", p.epoch as u64, p.epochs as u64);
                !jobs.cancelled()
            })
            .map_err(|e| failed(&e))?;
            let outputs = (0..map.components)
                .map(|c| (0..n).map(|i| map.event(i)[c]).collect())
                .collect();
            Ok(Made {
                outputs,
                summary: format!("{n} events, {} epochs", map.epochs),
                used: None,
            })
        }
        Method::Flowsom {
            xdim,
            ydim,
            metaclusters,
            passes,
        } => {
            let columns: Vec<Vec<f64>> = (0..dims)
                .map(|d| (0..n).map(|i| f64::from(gathered.values[i * dims + d])).collect())
                .collect();
            let views: Vec<&[f64]> = columns.iter().map(Vec::as_slice).collect();
            let events = Events::new(&views).map_err(|e| failed(&e))?;
            let mut options = FlowSomOptions::default();
            options.som.xdim = *xdim;
            options.som.ydim = *ydim;
            options.som.rlen = *passes;
            options.som.seed = seed;
            options.metacluster.k = *metaclusters;
            options.metacluster.seed = seed;
            jobs.set("Clustering", 0, 0);
            let result = FlowSom::run(&events, &options, Some(&jobs.cancel)).map_err(|e| failed(&e))?;
            let meta = result.event_metaclusters(&result.event_nodes);
            Ok(Made {
                outputs: vec![
                    meta.iter().map(|m| (m + 1) as f32).collect(),
                    result.event_nodes.iter().map(|m| (m + 1) as f32).collect(),
                ],
                summary: format!(
                    "{n} events, {} nodes, {} metaclusters",
                    result.som.nodes(),
                    result.metaclusters()
                ),
                used: None,
            })
        }
        Method::Plugin { options, .. } => {
            let plugin = plugin.ok_or_else(|| AppError::internal("A plugin run lost its plugin."))?;
            jobs.set("Running the plugin", 0, 0);
            let progress = |step: u64, of: u64| jobs.set("Running the plugin", step, of);
            let control = flowgo_plugin::Control {
                cancel: &jobs.cancel,
                progress: &progress,
            };
            let input = flowgo_plugin::Input {
                names: plugin.names,
                values: &gathered.values,
            };
            let results = flowgo_plugin::run(&plugin.installed, input, options, seed, &plugin.work, &control)
                .map_err(|e| match e {
                    flowgo_plugin::PluginError::Cancelled => cancelled(),
                    e => failed(&e),
                })?;
            let manifest = &plugin.installed.manifest;
            Ok(Made {
                outputs: results.outputs,
                summary: format!(
                    "{n} events, {}{} in {:.1} s",
                    manifest.name,
                    if manifest.version.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", manifest.version)
                    },
                    results.elapsed.as_secs_f64()
                ),
                used: None,
            })
        }
    }
}

/// What the default axis of an output spans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    /// Every value, with a margin.
    All,
    /// The cluster numbers with half a step either side.
    Clusters,
    /// All but the outermost thousandth of the values at each end, with a
    /// margin: one odd image would otherwise squeeze every other cell.
    Most,
}

/// The default axis of an output.
fn axis_of(axis: Axis, values: &[f32]) -> (f64, f64) {
    if axis == Axis::Most {
        let mut finite: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
        finite.sort_unstable_by(f32::total_cmp);
        let cut = finite.len() / 1000;
        return axis_of(Axis::All, &finite[cut..finite.len() - cut]);
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in values.iter().filter(|v| v.is_finite()) {
        lo = lo.min(f64::from(*v));
        hi = hi.max(f64::from(*v));
    }
    if !(lo.is_finite() && hi.is_finite()) {
        return (0.0, 1.0);
    }
    if axis == Axis::Clusters {
        return (0.0, hi + 1.0);
    }
    let margin = ((hi - lo) * 0.05).max(1e-3);
    (lo - margin, hi + margin)
}

impl Session {
    /// Computes a run's values and files them in the cache. `start` is the
    /// position of its first output: nothing it reads may be at or after it.
    fn compute(
        &self,
        cache: &EventCache,
        sample: &Sampled,
        embedding: &SampleEmbedding,
    ) -> Result<(Vec<Column>, Made), AppError> {
        let spec = &embedding.record.spec;
        sample.shown(spec.population)?;
        let sub = match spec.population {
            Some(id) => Some(lineage(&sample.resolved.tree, PopulationId(id))?),
            None => None,
        };
        let mut wanted = embedding.inputs.clone();
        if let Some(sub) = &sub {
            for parameter in flowgo_analysis::gate_parameters(sub) {
                if !wanted.contains(&parameter) {
                    wanted.push(parameter);
                }
            }
        }
        if wanted.iter().any(|p| *p >= embedding.start) {
            return Err(AppError::invalid(format!(
                "The {} run cannot use its own results or later ones.",
                spec.method.title()
            )));
        }
        let mut source = self.source(sample, &wanted)?;
        let scales = self.input_scales(sample, &embedding.inputs)?;
        let evaluation = match &sub {
            Some(sub) => Some(
                sub.evaluate(&sample.resolved.scales, &mut source)
                    .map_err(|e| AppError::new("cache", e.to_string()))?,
            ),
            None => None,
        };
        let mask = match (&evaluation, spec.population) {
            (Some(evaluation), Some(id)) => Some(
                evaluation
                    .mask(PopulationId(id))
                    .ok_or_else(|| sample.not_shown(id))?,
            ),
            _ => None,
        };
        let plugin = match &spec.method {
            Method::Plugin { plugin, .. } => Some(PluginRun {
                installed: self.plugin(plugin)?,
                work: self.config.cache_dir.join("plugin-runs"),
                names: &spec.inputs,
            }),
            _ => None,
        };
        let linear = plugin
            .as_ref()
            .is_some_and(|p| p.installed.manifest.values == flowgo_plugin::Values::Linear);
        let gathered = gather(
            &mut source,
            mask,
            &embedding.inputs,
            (!linear).then_some(scales.as_slice()),
            spec.events,
            spec.seed,
            &self.jobs,
        )?;
        if gathered.events.is_empty() {
            return Err(AppError::invalid("The population has no events to run on."));
        }
        let made = match &spec.method {
            Method::Images(method) => {
                crate::image_measure::measure(method, &sample.record.name, &gathered.events, &self.jobs)?
            }
            _ => run_method(
                &spec.method,
                &gathered,
                embedding.inputs.len(),
                spec.seed,
                plugin.as_ref(),
                &self.jobs,
            )?,
        };
        if made.outputs.len() != embedding.record.outputs.len() {
            return Err(AppError::invalid(format!(
                "The {} now makes {} parameters where this run made {}. Run it again.",
                spec.method.title(),
                made.outputs.len(),
                embedding.record.outputs.len()
            )));
        }
        jobs_saving(&self.jobs);
        let keys = output_keys(spec, made.outputs.len(), &source, &embedding.inputs, &scales)?;
        let total = source.event_count();
        let columns: Vec<(ColumnKey, ValueType)> = keys.iter().map(|k| (*k, ValueType::F32)).collect();
        let mut builder = cache.builder(source.source_id(), total, &columns)?;
        let mut full = vec![f32::NAN; usize::try_from(total).unwrap_or(0)];
        for (at, values) in made.outputs.iter().enumerate() {
            full.fill(f32::NAN);
            for (event, value) in gathered.events.iter().zip(values) {
                full[*event as usize] = *value;
            }
            builder.push_f32(at, &full)?;
        }
        Ok((builder.finish()?, made))
    }

    fn input_scales(&self, sample: &Sampled, inputs: &[ParameterId]) -> Result<Vec<Scale>, AppError> {
        inputs
            .iter()
            .map(|p| self.scale_at(sample, *p).map(|(scale, _)| scale))
            .collect()
    }

    /// Gives `source` the outputs of a run, from the cache or computed
    /// again. Its inputs must be in `source` already.
    pub(crate) fn add_embedding(
        &self,
        cache: &EventCache,
        source: &mut CacheSource,
        sample: &Sampled,
        embedding: &SampleEmbedding,
    ) -> Result<(), AppError> {
        let scales = self.input_scales(sample, &embedding.inputs)?;
        let keys = output_keys(
            &embedding.record.spec,
            embedding.record.outputs.len(),
            source,
            &embedding.inputs,
            &scales,
        )?;
        let mut found = Vec::new();
        for key in &keys {
            match cache.lookup(source.source_id(), *key)? {
                Some(column) => found.push(column),
                None => break,
            }
        }
        if found.len() != keys.len() {
            let _running = self.start_job(&embedding.record.spec.method.title(), false)?;
            found = self
                .compute(cache, sample, embedding)
                .map_err(|e| match &embedding.record.spec.method {
                    Method::Images(_) if e.code != "cancelled" => AppError::new(
                        e.code,
                        format!(
                            "The measurements of {}'s cell images have to be made again, and the images could not be read. Put them back where they were, or remove the measurements. {}",
                            sample.record.name, e.message
                        ),
                    ),
                    _ => e,
                })?
                .0;
        }
        for (position, column) in embedding.outputs().zip(found) {
            source.set(position, column, 1.0)?;
        }
        Ok(())
    }

    /// Marks a run as going. A run the person starts refuses to start while
    /// another goes; one computed again for a plot while another goes
    /// leaves the status to that one.
    fn start_job(&self, method: &str, exclusive: bool) -> Result<Running<'_>, AppError> {
        let mut status = self.jobs.status.lock().unwrap_or_else(PoisonError::into_inner);
        if status.running {
            if exclusive {
                return Err(AppError::new(
                    "busy",
                    format!("A {} run is going. Wait for it or stop it first.", status.method),
                ));
            }
            return Ok(Running(None));
        }
        *status = EmbedStatus {
            running: true,
            method: method.to_owned(),
            phase: "Starting".into(),
            step: 0,
            of: 0,
        };
        if exclusive {
            self.jobs.cancel.store(false, Ordering::Relaxed);
        }
        Ok(Running(Some(&self.jobs)))
    }

    /// Runs t-SNE, UMAP or FlowSOM on a population and adds its results to
    /// the sample as new parameters, as one step of undo.
    pub fn run_embedding(&self, arguments: RunArgs) -> Result<RunReport, AppError> {
        if matches!(arguments.method, Method::Images(_)) {
            return Err(AppError::invalid("Cell images are measured with images.measure."));
        }
        arguments.method.check()?;
        let manifest = match &arguments.method {
            Method::Plugin { plugin, options } => {
                let installed = self.plugin(plugin)?;
                installed
                    .manifest
                    .resolve_options(options)
                    .map_err(|e| AppError::invalid(e.to_string()))?;
                let count = arguments.parameters.len();
                if count < installed.manifest.min_inputs || count > installed.manifest.max_inputs {
                    return Err(AppError::invalid(format!(
                        "{} takes {} to {} parameters.",
                        installed.manifest.name, installed.manifest.min_inputs, installed.manifest.max_inputs
                    )));
                }
                Some(installed.manifest)
            }
            _ => None,
        };
        let sample = self.sampled(arguments.sample)?;
        if arguments.parameters.is_empty() || arguments.parameters.len() > MAX_INPUTS {
            return Err(AppError::invalid(format!(
                "Choose 1 to {MAX_INPUTS} parameters to run on."
            )));
        }
        let mut inputs = Vec::new();
        for position in &arguments.parameters {
            sample.check(*position)?;
            if !inputs.contains(position) {
                inputs.push(*position);
            }
        }
        let events = match arguments.events {
            Some(0) => return Err(AppError::invalid("A run needs at least one event.")),
            Some(n) if arguments.method.downsamples() && n > MAX_MAP_EVENTS => {
                return Err(AppError::invalid(format!(
                    "{} maps at most {MAX_MAP_EVENTS} events.",
                    arguments.method.title()
                )));
            }
            Some(n) => Some(n),
            None if arguments.method.downsamples() => Some(DEFAULT_EVENTS),
            None => manifest.as_ref().and_then(|m| m.default_events),
        };
        // Names that do not clash with the sample's: "TSNE_X", then
        // "TSNE_X_2" for a second run.
        let base = match &manifest {
            Some(manifest) => manifest.outputs.iter().map(|o| o.name.clone()).collect(),
            None => arguments.method.output_names(),
        };
        let axes: Vec<Axis> = match &manifest {
            Some(manifest) => manifest
                .outputs
                .iter()
                .map(|o| match o.kind {
                    flowgo_plugin::OutputKind::Cluster => Axis::Clusters,
                    _ => Axis::All,
                })
                .collect(),
            None if matches!(arguments.method, Method::Flowsom { .. }) => vec![Axis::Clusters; base.len()],
            None => vec![Axis::All; base.len()],
        };
        let spec = EmbedSpec {
            method: arguments.method,
            population: arguments.population,
            inputs: inputs.iter().map(|p| sample.names[*p].clone()).collect(),
            events,
            seed: arguments.seed.unwrap_or(1),
        };
        self.add_run(&sample, spec, inputs, &base, &axes)
    }

    /// Does a run and adds its results to the sample as parameters named
    /// `base`, each with its default axis, as one step of undo.
    pub(crate) fn add_run(
        &self,
        sample: &Sampled,
        spec: EmbedSpec,
        inputs: Vec<ParameterId>,
        base: &[String],
        axes: &[Axis],
    ) -> Result<RunReport, AppError> {
        if sample.embeddings.len() >= MAX_PER_SAMPLE {
            return Err(AppError::invalid(format!(
                "A sample can hold at most {MAX_PER_SAMPLE} runs."
            )));
        }
        let mut suffix = 1;
        let names = loop {
            let names: Vec<String> = base
                .iter()
                .map(|n| {
                    if suffix == 1 {
                        n.clone()
                    } else {
                        format!("{n}_{suffix}")
                    }
                })
                .collect();
            if names.iter().all(|n| sample.position(n).is_none()) {
                break names;
            }
            suffix += 1;
        };
        let mut record = EmbeddingRecord {
            v: 1,
            sample: sample.id,
            spec,
            outputs: names
                .into_iter()
                .map(|name| OutputRecord {
                    name,
                    min: 0.0,
                    max: 1.0,
                })
                .collect(),
            used: 0,
            summary: String::new(),
        };
        let embedding = SampleEmbedding {
            record: record.clone(),
            inputs,
            start: sample.names.len(),
        };
        let made = {
            let _running = self.start_job(&record.spec.method.title(), true)?;
            let cache = self.cache()?;
            self.compute(&cache, sample, &embedding)?.1
        };
        for ((output, values), axis) in record.outputs.iter_mut().zip(&made.outputs).zip(axes) {
            (output.min, output.max) = axis_of(*axis, values);
        }
        record.used = made
            .used
            .unwrap_or_else(|| made.outputs.first().map_or(0, |v| v.len() as u64));
        record.summary = made.summary;

        let bytes = serde_json::to_vec(&record)?;
        let label = format!("Run {} on {}", record.spec.method.title(), sample.record.name);
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        if !open.samples.contains_key(&record.sample) {
            return Err(AppError::not_found("The sample was removed during the run."));
        }
        let mut new_id = 0;
        let step = run(open, |file| {
            file.edit("embedding.create", &label, |edit| {
                new_id = edit.new_id();
                edit.put(EMBEDDING_KIND, &new_id.to_string(), &bytes)?;
                Ok(())
            })
        })?;
        Ok(RunReport {
            id: new_id,
            record,
            report: report(open, step)?,
        })
    }

    /// The runs of one sample, or of every sample.
    pub fn embeddings(&self, arguments: &ListArgs) -> Result<Vec<EmbedRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(stored(open)?
            .into_iter()
            .filter(|(_, r)| arguments.sample.is_none_or(|s| r.sample == s))
            .map(|(id, record)| EmbedRow { id, record })
            .collect())
    }

    /// Removes a run and its parameters, as one step of undo. Gates on them
    /// stay, and have no count until the run is back.
    pub fn remove_embedding(&self, arguments: &EmbedArgs) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let records = stored(open)?;
        let record = records
            .get(&arguments.id)
            .ok_or_else(|| AppError::not_found(format!("The workspace has no run {}.", arguments.id)))?;
        let label = format!(
            "Remove {} ({})",
            record.spec.method.title(),
            record
                .outputs
                .iter()
                .map(|o| o.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        let id = arguments.id.to_string();
        let step = run(open, |file| {
            file.edit("embedding.remove", &label, |edit| {
                edit.delete(EMBEDDING_KIND, &id)?;
                Ok(())
            })
        })?;
        report(open, step)
    }

    /// The folder FlowGo looks in for plugins, one per subfolder.
    pub fn plugins_folder(&self) -> std::path::PathBuf {
        self.config.data_dir.join("plugins")
    }

    /// One installed plugin, by id.
    fn plugin(&self, id: &str) -> Result<flowgo_plugin::Installed, AppError> {
        flowgo_plugin::find(&self.plugins_folder(), id).map_err(|e| AppError::not_found(e.to_string()))
    }

    /// The installed plugins, and the folders that hold a plugin that
    /// cannot be loaded. The folder is made when missing, so the person
    /// can open it.
    pub fn plugins(&self) -> PluginList {
        let folder = self.plugins_folder();
        let _ = std::fs::create_dir_all(&folder);
        let (installed, broken) = flowgo_plugin::discover(&folder);
        PluginList {
            folder: folder.display().to_string(),
            plugins: installed
                .into_iter()
                .map(|p| PluginRow {
                    id: p.id,
                    manifest: p.manifest,
                })
                .collect(),
            broken,
        }
    }

    /// How far the run in progress is.
    pub fn embed_status(&self) -> EmbedStatus {
        self.jobs
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Asks the run in progress to stop. It stops within one iteration.
    pub fn embed_cancel(&self) -> EmbedStatus {
        self.jobs.cancel.store(true, Ordering::Relaxed);
        self.embed_status()
    }
}

fn jobs_saving(jobs: &Jobs) {
    jobs.set("Saving", 0, 0);
}

fn report(open: &Open, step: Option<Step>) -> Result<GateReport, AppError> {
    gate_report(open, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(sample: u64, inputs: &[&str], outputs: &[&str]) -> EmbeddingRecord {
        EmbeddingRecord {
            v: 1,
            sample,
            spec: EmbedSpec {
                method: Method::Tsne {
                    iterations: 1000,
                    perplexity: 30.0,
                    learning_rate: None,
                    opt_sne: true,
                },
                population: None,
                inputs: inputs.iter().map(|s| (*s).to_owned()).collect(),
                events: Some(1000),
                seed: 1,
            },
            outputs: outputs
                .iter()
                .map(|n| OutputRecord {
                    name: (*n).to_owned(),
                    min: 0.0,
                    max: 1.0,
                })
                .collect(),
            used: 0,
            summary: String::new(),
        }
    }

    #[test]
    fn a_sample_gets_its_own_runs_whose_inputs_it_has() {
        let mut records = BTreeMap::new();
        records.insert(1, record(7, &["A", "B"], &["TSNE_X", "TSNE_Y"]));
        records.insert(2, record(8, &["A", "B"], &["TSNE_X", "TSNE_Y"]));
        records.insert(3, record(7, &["A", "Z"], &["UMAP_1", "UMAP_2"]));
        records.insert(
            4,
            record(7, &["TSNE_X", "B"], &["FlowSOM_metacluster", "FlowSOM_node"]),
        );
        let mut names = vec!["A".to_owned(), "B".to_owned()];
        let fitted = for_sample(&records, 7, &mut names);
        assert_eq!(fitted.len(), 2);
        assert_eq!(fitted[0].start, 2);
        assert_eq!(fitted[1].inputs, vec![2, 1]);
        assert_eq!(fitted[1].outputs(), 4..6);
        assert_eq!(
            names,
            [
                "A",
                "B",
                "TSNE_X",
                "TSNE_Y",
                "FlowSOM_metacluster",
                "FlowSOM_node"
            ]
        );
    }

    #[test]
    fn settings_are_read_with_defaults_and_checked() {
        let args: RunArgs =
            serde_json::from_str(r#"{"sample":1,"parameters":[0,1],"method":"umap"}"#).unwrap();
        assert_eq!(
            args.method,
            Method::Umap {
                neighbors: 15,
                min_dist: 0.5,
                components: 2
            }
        );
        args.method.check().unwrap();
        let bad: RunArgs =
            serde_json::from_str(r#"{"sample":1,"parameters":[0],"method":"tsne","perplexity":500}"#)
                .unwrap();
        assert!(bad.method.check().is_err());
        let som: RunArgs =
            serde_json::from_str(r#"{"sample":1,"parameters":[0],"method":"flowsom","metaclusters":12}"#)
                .unwrap();
        som.method.check().unwrap();
        assert!(!som.method.downsamples());
    }
}
