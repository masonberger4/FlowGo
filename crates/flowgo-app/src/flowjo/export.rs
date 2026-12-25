//! Writing the open workspace as a FlowJo workspace.
//!
//! When the workspace was imported from a `.wsp` file that is still where
//! it was, the save starts from that file: each imported sample is compared
//! with what the import stored for it, and only what was changed in FlowGo
//! is written anew. An unchanged workspace gives back FlowJo's file byte
//! for byte. Anything else is written whole.
//!
//! # What is carried over, and what is not
//!
//! * Gates: renamed, moved, redrawn, added and removed populations. The
//!   count of a changed population, and of every population below it, is
//!   the count FlowGo computes. The values FlowJo stored for their
//!   statistics are cleared, since they were computed on other events.
//! * Axis scales that were changed.
//! * A matrix that was changed or newly applied, and one that was taken off.
//!   What its results measure goes along in an attribute FlowJo does not know.
//! * Samples added in FlowGo and samples removed in FlowGo.
//! * Groups: made, changed and removed in FlowGo, with their own gates
//!   (see the `groups` module beside this one).
//! * Layouts: made, changed and removed in FlowGo (see the `layouts`
//!   module beside this one).
//! * Tables: made, changed and removed in FlowGo (see the `tables` module
//!   beside this one). A column of FlowJo's that FlowGo could not import stays as it was.
//! * Not yet: derived parameters and results of t-SNE, UMAP and FlowSOM. A
//!   note names the gates that are on one.
//! * Not yet: statistics added in FlowGo (the workspace file does not hold
//!   any).
//!
//! FlowJo opens files written here with changed layouts and polygon gates;
//! tables and groups made in FlowGo are unchecked. See `flowgo_wsp`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use flowgo_analysis::{MatrixId, NamedRule, StoredPopulation, TreeDef, matrix_to_bytes};
use flowgo_comp::SpilloverMatrix;
use flowgo_fcs::FcsFile;
use flowgo_fcs::scale::flowjo_rescale;
use flowgo_gate::{Interval, PopulationId, Rule, Scale, Shape};
use flowgo_layout::LayoutRecord;
use flowgo_wsp::{
    AxisTransform, Binder, FileIdentity, GateDef, GateDimension, GateShape, Matrix, NodeSpans, ParameterName,
    PopulationKind, PopulationNode, Sample, Span, TransformDef, Workspace, read_file, save, write_new,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::groups::{GROUP_LINK_KIND, GroupLink, GroupsNow};
use super::import::bound;
use super::layouts::{LAYOUT_LINK_KIND, LayoutLink, LayoutsNow};
use super::locate::path_uri;
use super::tables::{TABLE_LINK_KIND, TableLink, TablesNow};
use super::{LINK_KIND, ORIGIN_KIND, OriginRecord, SampleLink, unreadable};
use crate::derived;
use crate::embed;
use crate::error::{AppError, file_name};
use crate::gating::ScaleSpec;
use crate::groups::{GroupRecord, stored as stored_groups, tree_key};
use crate::keywords::with_edits;
use crate::layout::stored as stored_layouts;
use crate::sample::{PanelRecord, SampleRecord};
use crate::session::{Open, Session};
use crate::tables::{TableRecord, stored as stored_tables};

/// The arguments of `flowjo.save`.
#[derive(Debug, Clone, Deserialize)]
pub struct SaveArgs {
    /// The `.wsp` file to write. `.wsp` is added to a name without an
    /// extension.
    pub path: PathBuf,
}

/// What saving for FlowJo wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowJoSaveReport {
    /// The file that was written.
    pub path: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// The samples in it.
    pub samples: usize,
    /// The populations of all its samples together.
    pub populations: usize,
    /// The FlowJo workspace it was built on, when there was one: everything
    /// FlowGo did not change is copied from that file.
    pub based_on: Option<String>,
    /// How many elements of that file were written anew. 0 means the file
    /// is identical to the one FlowJo wrote.
    pub changed: usize,
    /// What could not be carried over, one line each.
    pub notes: Vec<String>,
}

/// What a save needs of the open workspace, copied out so that the lock is
/// not held while files are read and written.
struct Snapshot {
    samples: BTreeMap<u64, SampleRecord>,
    panels: HashMap<String, Arc<PanelRecord>>,
    trees: BTreeMap<u64, TreeDef>,
    matrices: BTreeMap<u64, (MatrixId, SpilloverMatrix)>,
    origins: BTreeMap<u64, OriginRecord>,
    links: BTreeMap<u64, SampleLink>,
    groups: BTreeMap<u64, GroupRecord>,
    group_links: BTreeMap<u64, GroupLink>,
    group_trees: BTreeMap<u64, TreeDef>,
    layouts: BTreeMap<u64, LayoutRecord>,
    layout_links: BTreeMap<u64, LayoutLink>,
    tables: BTreeMap<u64, TableRecord>,
    table_links: BTreeMap<u64, TableLink>,
    /// The names of the derived parameters and of the results of t-SNE,
    /// UMAP and FlowSOM, which a FlowJo file cannot be given.
    own_parameters: BTreeSet<String>,
    /// The gates that were moved from a dye corrected for cells off scale to
    /// the unmixed dye, by that dye.
    corrected: BTreeMap<String, BTreeSet<String>>,
}

impl Snapshot {
    fn of(open: &Open) -> Result<Snapshot, AppError> {
        let mut trees = BTreeMap::new();
        let mut matrices = BTreeMap::new();
        for id in open.samples.keys() {
            let key = id.to_string();
            if let Some(tree) = open.model.tree(&key) {
                trees.insert(*id, tree.clone());
            }
            if let Some(matrix) = open.model.matrix_of(&key) {
                if let Some(values) = open.model.matrix(matrix) {
                    matrices.insert(*id, (matrix, values.clone()));
                }
            }
        }
        let mut origins = BTreeMap::new();
        open.file.for_each(ORIGIN_KIND, |id, bytes| {
            if let (Ok(id), Ok(origin)) = (id.parse::<u64>(), serde_json::from_slice::<OriginRecord>(bytes)) {
                origins.insert(id, origin);
            }
        })?;
        let mut links = BTreeMap::new();
        open.file.for_each(LINK_KIND, |id, bytes| {
            if let (Ok(id), Ok(link)) = (id.parse::<u64>(), serde_json::from_slice::<SampleLink>(bytes)) {
                links.insert(id, link);
            }
        })?;
        let groups = stored_groups(open)?;
        let mut group_links = BTreeMap::new();
        open.file.for_each(GROUP_LINK_KIND, |id, bytes| {
            if let (Ok(id), Ok(link)) = (id.parse::<u64>(), serde_json::from_slice::<GroupLink>(bytes)) {
                group_links.insert(id, link);
            }
        })?;
        let mut group_trees: BTreeMap<u64, TreeDef> = groups
            .keys()
            .filter_map(|id| Some((*id, open.model.tree(&tree_key(*id))?.clone())))
            .collect();
        let layouts = stored_layouts(open)?;
        let mut layout_links = BTreeMap::new();
        open.file.for_each(LAYOUT_LINK_KIND, |id, bytes| {
            if let (Ok(id), Ok(link)) = (id.parse::<u64>(), serde_json::from_slice::<LayoutLink>(bytes)) {
                layout_links.insert(id, link);
            }
        })?;
        let tables = stored_tables(open)?;
        let mut table_links = BTreeMap::new();
        open.file.for_each(TABLE_LINK_KIND, |id, bytes| {
            if let (Ok(id), Ok(link)) = (id.parse::<u64>(), serde_json::from_slice::<TableLink>(bytes)) {
                table_links.insert(id, link);
            }
        })?;
        let derived = derived::stored(open)?;
        // A live gate on a dye corrected for cells off scale goes on the
        // unmixed dye itself, which a FlowJo file can hold.
        let mut corrected: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for record in derived.values() {
            let Some(corrects) = &record.corrects else {
                continue;
            };
            for tree in trees.values_mut().chain(group_trees.values_mut()) {
                let on = |name: &String| *name == record.name;
                let gates: Vec<String> = tree
                    .populations()
                    .filter(|(_, population)| population.rule.parameters().iter().any(on))
                    .map(|(_, population)| population.name.clone())
                    .collect();
                if !gates.is_empty() {
                    *tree = tree.with_parameter(&record.name, &corrects.dye);
                    corrected.entry(corrects.dye.clone()).or_default().extend(gates);
                }
            }
        }
        let own_parameters = derived
            .into_values()
            .map(|record| record.name)
            .chain(
                embed::stored(open)?
                    .into_values()
                    .flat_map(|record| record.outputs)
                    .map(|output| output.name),
            )
            .collect();
        Ok(Snapshot {
            own_parameters,
            corrected,
            tables,
            table_links,
            layouts,
            layout_links,
            groups,
            group_links,
            group_trees,
            samples: open.samples.clone(),
            panels: open.panels.clone(),
            trees,
            matrices,
            origins,
            links,
        })
    }

    /// A line for each dye whose gates were corrected for cells off scale.
    fn gates_on_corrected_dyes(&self) -> impl Iterator<Item = String> + '_ {
        self.corrected.iter().map(|(dye, gates)| {
            let gates: Vec<&str> = gates.iter().map(String::as_str).collect();
            format!(
                "These gates are written on {dye}, which is wrong for cells off the instrument's scale: {}. \
                 FlowGo reads the dye of such cells apart and FlowJo does not, so there the gates keep many \
                 of them whatever their state, and the counts differ in samples that hold many.",
                gates.join(", ")
            )
        })
    }

    /// A line for each parameter of FlowGo's own that gates are on: the
    /// gates are written, and nothing in the file says what it is.
    fn gates_without_parameter(&self) -> Vec<String> {
        let mut gates: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for tree in self.trees.values().chain(self.group_trees.values()) {
            for (_, population) in tree.populations() {
                for name in population.rule.parameters() {
                    if let Some(own) = self.own_parameters.get(name.as_str()) {
                        gates.entry(own).or_default().insert(&population.name);
                    }
                }
            }
        }
        gates
            .into_iter()
            .map(|(parameter, gates)| {
                let gates: Vec<&str> = gates.into_iter().collect();
                format!(
                    "The parameter {parameter} is not written, because FlowGo cannot write derived \
                     parameters into a FlowJo file yet. These gates are on it and have no events until \
                     there is a parameter of that name: {}.",
                    gates.join(", ")
                )
            })
            .collect()
    }

    /// The FlowJo workspace to build on: the one most samples came from,
    /// if it is still the file that was imported.
    fn base(&self) -> Option<(u64, &OriginRecord)> {
        let mut uses: BTreeMap<u64, usize> = BTreeMap::new();
        for link in self.links.values() {
            *uses.entry(link.origin).or_default() += 1;
        }
        self.origins
            .iter()
            .filter(|(id, origin)| {
                uses.contains_key(id)
                    && fs::metadata(&origin.path)
                        .is_ok_and(|file| file.is_file() && file.len() == origin.bytes)
            })
            .max_by_key(|(id, _)| uses.get(id).copied().unwrap_or(0))
            .map(|(id, origin)| (*id, origin))
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn not_written(path: &Path, error: &dyn std::fmt::Display) -> AppError {
    AppError::new("io", format!("{} could not be written: {error}", file_name(path)))
}

/// FlowJo's transform element for a scale.
pub(crate) fn transform_of(scale: &Scale) -> Arc<TransformDef> {
    let wsp = scale.settings().to_wsp();
    Arc::new(TransformDef {
        element: wsp.element.to_owned(),
        attributes: wsp
            .attributes
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    })
}

/// The four points FlowJo keeps on the outline of an ellipse: the ends of
/// its long axis and of its short axis.
fn ellipse_edge(foci: &[[f64; 2]; 2], distance: f64) -> Vec<[f64; 2]> {
    let [a, b] = *foci;
    let centre = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let between = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let along = if between > 0.0 {
        [(b[0] - a[0]) / between, (b[1] - a[1]) / between]
    } else {
        [1.0, 0.0]
    };
    let across = [-along[1], along[0]];
    let long = distance / 2.0;
    let short = (long * long - (between / 2.0).powi(2)).max(0.0).sqrt();
    vec![
        [centre[0] - long * along[0], centre[1] - long * along[1]],
        [centre[0] + long * along[0], centre[1] + long * along[1]],
        [centre[0] - short * across[0], centre[1] - short * across[1]],
        [centre[0] + short * across[0], centre[1] + short * across[1]],
    ]
}

fn dimension(parameter: String, range: &Interval) -> GateDimension {
    GateDimension {
        parameter,
        min: range.min,
        max: range.max,
    }
}

/// A stored rule in FlowJo's terms. `old` is what FlowJo had for the
/// population, whose gate id and drawing attributes are kept, and
/// `path_of` gives the path of names FlowJo knows a population by.
fn kind_of(
    rule: &NamedRule,
    old: Option<&PopulationKind>,
    path_of: impl Fn(PopulationId) -> Option<String>,
) -> Result<PopulationKind, String> {
    let paths = |all: &[PopulationId]| {
        all.iter()
            .map(|id| path_of(*id).ok_or_else(|| "it names a population that is not written".to_owned()))
            .collect::<Result<Vec<_>, _>>()
    };
    let gate = match rule.rule() {
        Rule::Gate(gate) => gate,
        Rule::Not(of) => return Ok(PopulationKind::Not(paths(&[*of])?)),
        Rule::And(all) => return Ok(PopulationKind::And(paths(all)?)),
        Rule::Or(any) => return Ok(PopulationKind::Or(paths(any)?)),
    };
    let name = |at: usize| {
        rule.parameters()
            .get(at)
            .cloned()
            .ok_or_else(|| "its gate is on a parameter without a name".to_owned())
    };
    let shape = match &gate.shape {
        Shape::Polygon { x, y, vertices } => GateShape::Polygon {
            x: name(*x)?,
            y: name(*y)?,
            vertices: vertices.clone(),
        },
        Shape::Rectangle {
            x,
            y,
            x_range,
            y_range,
        } => {
            // A side open at both ends, as each half of a bisector drawn on
            // a plot of two parameters has, limits nothing. FlowJo's own
            // bisector halves are range gates, so it is written as one.
            let open = |range: &Interval| range.min.is_none() && range.max.is_none();
            let dimensions = if open(y_range) && !open(x_range) {
                vec![dimension(name(*x)?, x_range)]
            } else if open(x_range) && !open(y_range) {
                vec![dimension(name(*y)?, y_range)]
            } else {
                vec![dimension(name(*x)?, x_range), dimension(name(*y)?, y_range)]
            };
            GateShape::Rectangle { dimensions }
        }
        Shape::Range { parameter, range } => GateShape::Rectangle {
            dimensions: vec![dimension(name(*parameter)?, range)],
        },
        Shape::Ellipse { x, y, foci, distance } => GateShape::Ellipse {
            x: name(*x)?,
            y: name(*y)?,
            foci: *foci,
            edge: ellipse_edge(foci, *distance),
            distance: *distance,
        },
    };
    let (id, parent_id, attributes) = match old {
        Some(PopulationKind::Gate(def)) => (def.id.clone(), def.parent_id.clone(), def.attributes.clone()),
        _ => (None, None, Vec::new()),
    };
    Ok(PopulationKind::Gate(GateDef {
        id,
        parent_id,
        shape,
        events_inside: !gate.inverted,
        resolution: Some(gate.resolution),
        attributes,
    }))
}

/// The path of names from the top of the tree to the population at `at`.
fn path(nodes: &[PopulationNode], at: usize) -> String {
    let mut names = vec![nodes[at].name.as_str()];
    let mut above = nodes[at].parent;
    while let Some(parent) = above.filter(|parent| *parent < nodes.len() && names.len() <= nodes.len()) {
        names.push(nodes[parent].name.as_str());
        above = nodes[parent].parent;
    }
    names.reverse();
    names.join("/")
}

/// A matrix with the attributes a FlowJo file gives one. A matrix that came
/// from a FlowJo file has its own and keeps them.
///
/// The id is made from the matrix itself, so that saving again gives the
/// same file and two matrices never share one. The detectors the results are
/// named after come first, in the order of the results: FlowKit refuses a
/// spectral matrix in any other order.
fn as_flowjos(matrix: &SpilloverMatrix) -> SpilloverMatrix {
    if !matrix.attributes.is_empty() {
        return matrix.clone();
    }
    let mut dressed = named_first(matrix).unwrap_or_else(|| matrix.clone());
    let digest = Sha256::digest(matrix_to_bytes(matrix));
    let hex: String = digest.iter().take(16).map(|byte| format!("{byte:02x}")).collect();
    let id = [&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-");
    let mut add = |name: &str, value: &str| dressed.attributes.push((name.to_owned(), value.to_owned()));
    if matrix.spectral {
        // Readers of the format ask for the kind of fit: ordinary least
        // squares, which is what FlowGo does.
        add("weightOptAlgorithmType", "OLS");
    }
    add("version", "FlowJo-10.10.1");
    add("status", "FINALIZED");
    add("transforms:id", &id);
    dressed
}

/// The matrix with the detectors its results are named after in front.
fn named_first(matrix: &SpilloverMatrix) -> Option<SpilloverMatrix> {
    let named: Vec<usize> = matrix
        .outputs()
        .iter()
        .map(|output| matrix.detector_index(&output.detector))
        .collect::<Option<_>>()?;
    let rest = (0..matrix.detectors().len()).filter(|at| !named.contains(at));
    let order: Vec<usize> = named.iter().copied().chain(rest).collect();
    let detectors = order.iter().map(|at| matrix.detectors()[*at].clone()).collect();
    let values = (0..matrix.outputs().len())
        .filter_map(|output| matrix.row(output))
        .flat_map(|row| order.iter().map(|at| row[*at]))
        .collect();
    let mut sorted =
        SpilloverMatrix::new(matrix.name.clone(), matrix.outputs().to_vec(), detectors, values).ok()?;
    sorted.prefix.clone_from(&matrix.prefix);
    sorted.suffix.clone_from(&matrix.suffix);
    sorted.spectral = matrix.spectral;
    let weights = matrix.weights();
    sorted
        .set_weights(weights.map(|weights| order.iter().map(|at| weights[*at]).collect()))
        .ok()?;
    Some(sorted)
}

/// The place of an equal matrix in the workspace's list, added when there
/// is none.
fn matrix_place(matrices: &mut Vec<Matrix>, matrix: &SpilloverMatrix) -> usize {
    let matrix = as_flowjos(matrix);
    let wanted = matrix_to_bytes(&matrix);
    if let Some(at) = matrices
        .iter()
        .position(|listed| matrix_to_bytes(&listed.matrix) == wanted)
    {
        return at;
    }
    matrices.push(Matrix {
        id: matrix.attribute("transforms:id").map(str::to_owned),
        matrix,
        listed: true,
        span: Span::default(),
    });
    matrices.len() - 1
}

/// Every keyword of an FCS file, as FlowJo copies them into a workspace.
fn fcs_keywords(path: &str) -> Vec<(String, String)> {
    let Ok(file) = FcsFile::open(path) else {
        return Vec::new();
    };
    file.keywords()
        .iter()
        .filter_map(|keyword| {
            let value = file.keyword(keyword.key).ok()??;
            Some((keyword.key.to_owned(), value.into_owned()))
        })
        .collect()
}

struct Writer<'a> {
    session: &'a Session,
    snapshot: &'a Snapshot,
    binder: Binder,
    notes: Vec<String>,
    /// The FCS file of each sample that is new to the FlowJo workspace, by
    /// the `sampleID` it was given.
    new_files: HashMap<String, (String, BTreeMap<String, String>)>,
}

impl Writer<'_> {
    /// FlowGo's count of every population of a sample it can evaluate.
    fn counts(&mut self, sample: u64, name: &str) -> HashMap<u64, u64> {
        match self.session.gate_tree(sample) {
            Ok(tree) => {
                if let Some(problem) = tree.problem {
                    self.notes.push(format!(
                        "{name}: its populations are written without counts. {problem}"
                    ));
                }
                tree.populations
                    .iter()
                    .filter_map(|row| row.count.map(|count| (row.id, count)))
                    .collect()
            }
            Err(e) => {
                self.notes.push(format!(
                    "{name}: its populations are written without counts. {}",
                    e.message
                ));
                HashMap::new()
            }
        }
    }

    /// The axis each parameter of a sample is shown on, by name: stored, or
    /// FlowGo's default, which can be fitted to the events. FlowJo would
    /// otherwise show another one.
    fn shown_axes(&self, sample: u64) -> HashMap<String, Scale> {
        self.session
            .scales(sample)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| Some((row.name, row.scale.scale().ok()?)))
            .collect()
    }

    /// Brings one imported sample of the FlowJo workspace in line with what
    /// the FlowGo workspace now holds for it.
    fn update(
        &mut self,
        original: &Workspace,
        before: &Sample,
        after: &mut Sample,
        matrices: &mut Vec<Matrix>,
        id: u64,
        link: &SampleLink,
    ) {
        let def = self.snapshot.trees.get(&id);
        let drafts: BTreeMap<usize, _> = bound(original, before, &mut self.binder)
            .populations
            .into_iter()
            .collect();
        let id_of: BTreeMap<usize, PopulationId> = link
            .populations
            .iter()
            .map(|(population, at)| (*at, PopulationId(*population)))
            .collect();
        let known = |at: usize| id_of.get(&at).copied();

        // What happened to each population FlowJo had.
        let count = before.populations.len();
        let mut gone = vec![false; count];
        let mut changed: BTreeMap<usize, &StoredPopulation> = BTreeMap::new();
        for (at, node) in before.populations.iter().enumerate() {
            if node
                .parent
                .is_some_and(|parent| gone.get(parent).copied().unwrap_or(true))
            {
                gone[at] = true;
                continue;
            }
            // One that was never imported stays as FlowJo wrote it.
            let Some(population) = known(at) else {
                continue;
            };
            match def.and_then(|def| def.population(population)) {
                None => gone[at] = true,
                Some(now) => {
                    let then = drafts.get(&at).and_then(|draft| draft.stored(known));
                    if then.as_ref() != Some(now) {
                        changed.insert(at, now);
                    }
                }
            }
        }
        let imported: BTreeMap<PopulationId, usize> = id_of.iter().map(|(at, id)| (*id, *at)).collect();
        let fresh: Vec<(PopulationId, &StoredPopulation)> = def
            .map(|def| {
                def.populations()
                    .filter(|(population, _)| !imported.contains_key(population))
                    .collect()
            })
            .unwrap_or_default();

        if gone.contains(&true) || !changed.is_empty() || !fresh.is_empty() {
            let mut place: Vec<Option<usize>> = vec![None; count];
            let mut nodes: Vec<PopulationNode> = Vec::with_capacity(count + fresh.len());
            for (at, node) in before.populations.iter().enumerate() {
                if !gone[at] {
                    place[at] = Some(nodes.len());
                    nodes.push(node.clone());
                }
            }
            for node in &mut nodes {
                node.parent = node.parent.and_then(|parent| place[parent]);
            }
            let mut place_of: BTreeMap<PopulationId, usize> = imported
                .iter()
                .filter_map(|(population, at)| place[*at].map(|now| (*population, now)))
                .collect();
            let mut affected = vec![false; nodes.len()];
            let mut rules: Vec<(usize, &StoredPopulation)> = Vec::new();
            for (at, now) in &changed {
                let Some(at) = place[*at] else {
                    continue;
                };
                nodes[at].name.clone_from(&now.name);
                nodes[at].parent = now.parent.and_then(|parent| place_of.get(&parent).copied());
                affected[at] = true;
                rules.push((at, now));
            }
            for (population, now) in &fresh {
                let parent = match now.parent {
                    Some(parent) => match place_of.get(&parent) {
                        Some(at) => Some(*at),
                        None => {
                            self.notes.push(format!(
                                "{}: the population {} is not written, because its parent is not.",
                                before.name, now.name
                            ));
                            continue;
                        }
                    },
                    None => None,
                };
                place_of.insert(*population, nodes.len());
                rules.push((nodes.len(), now));
                affected.push(true);
                nodes.push(PopulationNode {
                    name: now.name.clone(),
                    parent,
                    kind: PopulationKind::Other(String::new()),
                    count: None,
                    attributes: Vec::new(),
                    statistics: Vec::new(),
                    span: Span::default(),
                    spans: NodeSpans::default(),
                });
            }
            // Rules last, when every population has its place and its name.
            for (at, now) in rules {
                let made = kind_of(&now.rule, Some(&nodes[at].kind), |population| {
                    place_of.get(&population).map(|at| path(&nodes, *at))
                });
                match made {
                    Ok(kind) => nodes[at].kind = kind,
                    Err(why) => self.notes.push(format!(
                        "{}: the population {} keeps the gate FlowJo had, because {why}.",
                        before.name, now.name
                    )),
                }
            }
            // A change reaches every population below it, and a boolean
            // gate may name any of them.
            for at in 0..nodes.len() {
                let below = nodes[at].parent.is_some_and(|parent| affected[parent]);
                let boolean = !matches!(nodes[at].kind, PopulationKind::Gate(_));
                affected[at] = affected[at] || below || boolean;
            }
            let counts = self.counts(id, &before.name);
            let population_at: BTreeMap<usize, PopulationId> =
                place_of.iter().map(|(id, at)| (*at, *id)).collect();
            for (at, node) in nodes.iter_mut().enumerate() {
                if !affected[at] {
                    continue;
                }
                if let Some(population) = population_at.get(&at) {
                    node.count = counts.get(&population.0).copied();
                }
                for statistic in &mut node.statistics {
                    statistic.value = None;
                }
            }
            after.populations = nodes;
        }

        if let Some(def) = def {
            for (parameter, scale) in def.scales() {
                match after
                    .transforms
                    .iter_mut()
                    .find(|axis| &*axis.parameter == parameter)
                {
                    Some(axis) => {
                        if self.binder.scale(&axis.transform).ok().as_ref() != Some(scale) {
                            axis.transform = transform_of(scale);
                        }
                    }
                    None => after.transforms.push(AxisTransform {
                        parameter: Arc::from(parameter),
                        transform: transform_of(scale),
                        span: Span::default(),
                    }),
                }
            }
        }

        let now = self.snapshot.matrices.get(&id);
        let same = match (now, original.matrix_of(before)) {
            (None, None) => true,
            (Some((matrix, values)), Some(then)) => {
                link.matrix == Some(matrix.0) && matrix_to_bytes(values) == matrix_to_bytes(then)
            }
            _ => false,
        };
        if !same {
            after.matrix = now.map(|(_, values)| matrix_place(matrices, values));
            if let Some((_, values)) = now {
                let shown = self.shown_axes(id);
                for name in values.output_names() {
                    let Some(scale) = shown.get(&name) else {
                        continue;
                    };
                    if !after.transforms.iter().any(|axis| *axis.parameter == *name) {
                        after.transforms.push(AxisTransform {
                            parameter: Arc::from(name),
                            transform: transform_of(scale),
                            span: Span::default(),
                        });
                    }
                }
            }
        }
    }

    /// A sample that the FlowJo workspace does not have, from the FlowGo
    /// workspace alone.
    fn fresh(&mut self, id: u64, wsp_id: String, matrices: &mut Vec<Matrix>) -> Option<Sample> {
        let record = self.snapshot.samples.get(&id)?;
        let Some(panel) = self.snapshot.panels.get(&record.panel) else {
            self.notes.push(format!(
                "{}: not written, because its parameter list is missing.",
                record.name
            ));
            return None;
        };
        let def = self.snapshot.trees.get(&id);
        let matrix = self.snapshot.matrices.get(&id).map(|(_, values)| values);
        let rescale = record.cytometer().map_or(1.0, flowjo_rescale);

        let shown = self.shown_axes(id);

        let mut parameters: Vec<ParameterName> = Vec::new();
        let mut transforms = Vec::new();
        let mut axis = |name: &str, fallback: Option<Scale>| {
            if let Some(scale) = def.and_then(|def| def.scale(name)).cloned().or(fallback) {
                transforms.push(AxisTransform {
                    parameter: Arc::from(name),
                    transform: transform_of(&scale),
                    span: Span::default(),
                });
            }
        };
        for parameter in &panel.parameters {
            parameters.push(ParameterName {
                name: Arc::from(parameter.name.as_str()),
                label: Arc::from(parameter.label.as_deref().unwrap_or("")),
            });
            let fallback = shown.get(&parameter.name).cloned().or_else(|| {
                ScaleSpec::default_for(&parameter.name, parameter.range / rescale, record.cytometer())
                    .scale()
                    .ok()
            });
            axis(&parameter.name, fallback);
        }
        let file_parameter_count = parameters.len();
        if let Some(matrix) = matrix {
            for (name, output) in matrix.output_names().into_iter().zip(matrix.outputs()) {
                if !parameters.iter().any(|known| *known.name == *name) {
                    axis(&name, shown.get(&name).cloned());
                    parameters.push(ParameterName {
                        name: Arc::from(name.as_str()),
                        label: Arc::from(output.label.as_deref().unwrap_or("")),
                    });
                }
            }
        }

        let counts = if def.is_some_and(|def| def.populations().next().is_some()) {
            self.counts(id, &record.name)
        } else {
            HashMap::new()
        };
        let (nodes, unwritten) = def.map(|def| nodes_of(def, &counts)).unwrap_or_default();
        for (name, why) in unwritten {
            self.notes.push(format!(
                "{}: the population {name} is not written, because {why}.",
                record.name
            ));
        }

        self.new_files
            .insert(wsp_id.clone(), (record.path.clone(), record.edited.clone()));
        Some(Sample {
            id: wsp_id,
            name: record.name.clone(),
            uri: path_uri(&record.path),
            identity: FileIdentity {
                file_name: Some(record.name.clone()),
                events: Some(record.events),
                ..FileIdentity::default()
            },
            parameters: parameters.into(),
            file_parameter_count,
            transforms,
            matrix: matrix.map(|values| matrix_place(matrices, values)),
            event_count: Some(record.events),
            populations: nodes,
            ..Sample::default()
        })
    }
}

/// The populations of a stored tree as FlowJo's, a parent before its
/// children, with the counts `counts` gives by population id. Also the
/// populations that cannot be written, by name, each with the reason; the
/// populations gated from one of those are left out with it.
pub(crate) fn nodes_of(
    def: &TreeDef,
    counts: &HashMap<u64, u64>,
) -> (Vec<PopulationNode>, Vec<(String, String)>) {
    let mut nodes: Vec<PopulationNode> = Vec::new();
    let mut place_of: BTreeMap<PopulationId, usize> = BTreeMap::new();
    let mut rules = Vec::new();
    for (population, now) in def.populations() {
        let parent = match now.parent {
            Some(parent) => match place_of.get(&parent) {
                Some(at) => Some(*at),
                None => continue,
            },
            None => None,
        };
        place_of.insert(population, nodes.len());
        rules.push((nodes.len(), now));
        nodes.push(PopulationNode {
            name: now.name.clone(),
            parent,
            kind: PopulationKind::Other(String::new()),
            count: counts.get(&population.0).copied(),
            attributes: Vec::new(),
            statistics: Vec::new(),
            span: Span::default(),
            spans: NodeSpans::default(),
        });
    }
    let mut unwritten = Vec::new();
    let mut gone = vec![false; nodes.len()];
    for (at, now) in rules {
        match kind_of(&now.rule, None, |other| {
            place_of.get(&other).map(|at| path(&nodes, *at))
        }) {
            Ok(kind) => nodes[at].kind = kind,
            Err(why) => {
                unwritten.push((now.name.clone(), why));
                gone[at] = true;
            }
        }
    }
    if !unwritten.is_empty() {
        // Taken out together with everything gated from them.
        for at in 0..nodes.len() {
            gone[at] = gone[at] || nodes[at].parent.is_some_and(|parent| gone[parent]);
        }
        let mut place = vec![None; nodes.len()];
        let mut kept = Vec::new();
        for (at, node) in nodes.into_iter().enumerate() {
            if !gone[at] {
                place[at] = Some(kept.len());
                kept.push(node);
            }
        }
        for node in &mut kept {
            node.parent = node.parent.and_then(|parent| place[parent]);
        }
        nodes = kept;
    }
    (nodes, unwritten)
}

/// A `sampleID` no sample of the workspace has: one more than the largest
/// number in use.
fn next_id(workspace: &Workspace) -> u64 {
    workspace
        .samples
        .iter()
        .filter_map(|sample| sample.id.trim().parse::<u64>().ok())
        .max()
        .unwrap_or(0)
        + 1
}

impl Session {
    /// Writes the open workspace as a FlowJo workspace (`.wsp`).
    ///
    /// A workspace that was imported from a FlowJo file is saved as that
    /// file with FlowGo's changes in it; the FlowJo file itself is never
    /// written to, so the save needs another name. Any other workspace is
    /// written whole. The file appears under its name only when it is
    /// complete.
    pub fn flowjo_save(&self, arguments: &SaveArgs) -> Result<FlowJoSaveReport, AppError> {
        let snapshot = {
            let guard = self.lock();
            Snapshot::of(guard.as_ref().ok_or_else(AppError::no_workspace)?)?
        };
        if snapshot.samples.is_empty() {
            return Err(AppError::invalid(
                "The workspace has no samples yet, so there is nothing to save for FlowJo.",
            ));
        }
        let path = if arguments.path.extension().is_none() {
            arguments.path.with_extension("wsp")
        } else {
            arguments.path.clone()
        };
        if snapshot
            .origins
            .values()
            .any(|origin| same_file(Path::new(&origin.path), &path))
        {
            return Err(AppError::new(
                "exists",
                format!(
                    "{} is the FlowJo workspace this one was imported from. Choose another name: FlowGo \
                     never writes over it, so nothing in it can be lost.",
                    file_name(&path)
                ),
            ));
        }

        let mut writer = Writer {
            session: self,
            snapshot: &snapshot,
            binder: Binder::new(),
            notes: snapshot
                .gates_on_corrected_dyes()
                .chain(snapshot.gates_without_parameter())
                .collect(),
            new_files: HashMap::new(),
        };
        let base = snapshot.base();
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX));
        let written_name = file_name(&path);
        if base.is_none() {
            if let Some(origin) = snapshot.origins.values().next() {
                writer.notes.push(format!(
                    "{}.wsp is no longer the file that was imported, so this workspace was written whole. What \
                     FlowGo did not import of its groups, layouts and tables, such as a statistic FlowGo has no name for, is \
                     not in it.",
                    origin.name
                ));
            }
        }

        let part = PathBuf::from(format!("{}.part", path.display()));
        let out = File::create(&part).map_err(|e| not_written(&path, &e))?;
        let mut out = BufWriter::new(out);
        let written = (|| -> Result<(Workspace, usize), AppError> {
            match base {
                Some((origin_id, origin)) => {
                    let source = Path::new(&origin.path);
                    let original = read_file(source).map_err(|e| unreadable(source, &e))?;
                    let mut edited = original.clone();
                    let imported: HashMap<&str, (u64, &SampleLink)> = snapshot
                        .links
                        .iter()
                        .filter(|(_, link)| link.origin == origin_id)
                        .map(|(id, link)| (link.sample.as_str(), (*id, link)))
                        .collect();
                    let mut removed = Vec::new();
                    for (at, before) in original.samples.iter().enumerate() {
                        let Some((id, link)) = imported.get(before.id.as_str()) else {
                            continue;
                        };
                        if snapshot.samples.contains_key(id) {
                            let Workspace {
                                samples, matrices, ..
                            } = &mut edited;
                            writer.update(&original, before, &mut samples[at], matrices, *id, link);
                            if let Some(record) = snapshot.samples.get(id) {
                                samples[at].keyword_edits = record
                                    .edited
                                    .iter()
                                    .map(|(name, value)| (name.clone(), value.clone()))
                                    .collect();
                            }
                        } else {
                            removed.push(before.id.clone());
                        }
                    }
                    if !removed.is_empty() {
                        edited.samples.retain(|sample| !removed.contains(&sample.id));
                        for group in &mut edited.groups {
                            group.sample_ids.retain(|id| !removed.contains(id));
                        }
                    }
                    let mut wsp_of: BTreeMap<u64, String> = BTreeMap::new();
                    let mut next = next_id(&original);
                    for id in snapshot.samples.keys() {
                        if let Some(link) = snapshot.links.get(id).filter(|link| link.origin == origin_id) {
                            wsp_of.insert(*id, link.sample.clone());
                            continue;
                        }
                        let wsp_id = next.to_string();
                        if let Some(sample) = writer.fresh(*id, wsp_id.clone(), &mut edited.matrices) {
                            next += 1;
                            wsp_of.insert(*id, wsp_id.clone());
                            edited.samples.push(sample);
                            if let Some(all) =
                                edited.groups.iter_mut().find(|group| group.name == "All Samples")
                            {
                                all.sample_ids.push(wsp_id);
                            }
                        }
                    }
                    GroupsNow {
                        groups: &snapshot.groups,
                        links: &snapshot.group_links,
                        trees: &snapshot.group_trees,
                        samples: &snapshot.samples,
                        wsp_of: &wsp_of,
                    }
                    .carry(
                        origin_id,
                        &original,
                        &mut edited,
                        &mut writer.binder,
                        &mut writer.notes,
                    );
                    TablesNow {
                        tables: &snapshot.tables,
                        links: &snapshot.table_links,
                    }
                    .carry(origin_id, &written_name, &mut edited);
                    LayoutsNow {
                        layouts: &snapshot.layouts,
                        links: &snapshot.layout_links,
                        trees: &snapshot.trees,
                        wsp_of: &wsp_of,
                        millis,
                    }
                    .carry(origin_id, &written_name, &mut edited, &mut writer.notes);
                    let mut source = File::open(source).map_err(|e| not_written(&path, &e))?;
                    let files = &writer.new_files;
                    let keywords = |sample: &Sample| {
                        files
                            .get(&sample.id)
                            .map(|(file, edited)| with_edits(fcs_keywords(file), edited))
                            .unwrap_or_default()
                    };
                    let report = save(&mut source, &original, &edited, keywords, &mut out)
                        .map_err(|e| not_written(&path, &e))?;
                    writer.notes.extend(report.notes);
                    Ok((edited, report.edits))
                }
                None => {
                    let mut workspace = Workspace::default();
                    let mut wsp_of: BTreeMap<u64, String> = BTreeMap::new();
                    for (number, id) in snapshot.samples.keys().enumerate() {
                        let wsp_id = (number + 1).to_string();
                        if let Some(sample) = writer.fresh(*id, wsp_id.clone(), &mut workspace.matrices) {
                            wsp_of.insert(*id, wsp_id);
                            workspace.samples.push(sample);
                        }
                    }
                    workspace.groups = GroupsNow {
                        groups: &snapshot.groups,
                        links: &snapshot.group_links,
                        trees: &snapshot.group_trees,
                        samples: &snapshot.samples,
                        wsp_of: &wsp_of,
                    }
                    .all(&mut writer.notes);
                    TablesNow {
                        tables: &snapshot.tables,
                        links: &snapshot.table_links,
                    }
                    .all(&written_name, &mut workspace);
                    LayoutsNow {
                        layouts: &snapshot.layouts,
                        links: &snapshot.layout_links,
                        trees: &snapshot.trees,
                        wsp_of: &wsp_of,
                        millis,
                    }
                    .all(&written_name, &mut workspace, &mut writer.notes);
                    let files = &writer.new_files;
                    let keywords = |sample: &Sample| {
                        files
                            .get(&sample.id)
                            .map(|(file, edited)| with_edits(fcs_keywords(file), edited))
                            .unwrap_or_default()
                    };
                    write_new(&workspace, keywords, &mut out).map_err(|e| not_written(&path, &e))?;
                    let elements = workspace.samples.len();
                    Ok((workspace, elements))
                }
            }
        })();
        let finished = written.and_then(|done| {
            out.flush().map_err(|e| not_written(&path, &e))?;
            drop(out);
            fs::rename(&part, &path).map_err(|e| not_written(&path, &e))?;
            Ok(done)
        });
        let (workspace, changed) = match finished {
            Ok(done) => done,
            Err(error) => {
                let _ = fs::remove_file(&part);
                return Err(error);
            }
        };
        Ok(FlowJoSaveReport {
            path: path.display().to_string(),
            bytes: fs::metadata(&path).map_or(0, |file| file.len()),
            samples: workspace.samples.len(),
            populations: workspace
                .samples
                .iter()
                .map(|sample| sample.populations.len())
                .sum(),
            based_on: base.map(|(_, origin)| origin.path.clone()),
            changed,
            notes: writer.notes,
        })
    }
}
