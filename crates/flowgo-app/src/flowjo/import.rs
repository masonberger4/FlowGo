//! Reading a FlowJo workspace into the open FlowGo workspace.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use flowgo_analysis::{
    MATRIX_KIND, MatrixId, NamedRule, POPULATION_KIND, SAMPLE_MATRIX_KIND, SCALE_KIND, StoredPopulation,
    assignment_to_bytes, matrix_key, matrix_to_bytes, population_key, scale_key,
};
use flowgo_comp::SpilloverMatrix;
use flowgo_gate::{PopulationId, Rule, Scale};
use flowgo_journal::{Command, CommandError, Edit, Effect};
use flowgo_wsp::{Binder, Binding, GateShape, Link, PopulationKind, Sample, Workspace, read_file, relink};
use serde::{Deserialize, Serialize};

use super::groups::{ImportGroup, import_groups, put_groups};
use super::layouts::{
    ImportLayout, LAYOUT_LINK_KIND, LayoutLink, import_layouts, put_layouts, stored_places,
};
use super::locate::{candidates, each_file, identities};
use super::{LINK_KIND, ORIGIN_KIND, OriginRecord, SampleLink, stem, unreadable};
use crate::error::{AppError, file_name};
use crate::groups::GROUP_KIND;
use crate::layout::LAYOUT_KIND;
use crate::sample::{Inspected, PANEL_KIND, SAMPLE_KIND, SampleRecord, inspect};
use crate::session::{Session, Skipped, WorkspaceState, run};
use crate::tables::{TABLE_KIND, TableRecord};

/// The most notes about left-out populations a report carries. A plate of
/// samples with the same unreadable gate would otherwise repeat one line
/// hundreds of times.
const NOTE_LIMIT: usize = 200;

/// The arguments of `flowjo.inspect`.
#[derive(Debug, Clone, Deserialize)]
pub struct InspectArgs {
    /// The `.wsp` file.
    pub path: PathBuf,
    /// More folders to look for the FCS files in. The folder of the
    /// workspace is always searched.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
}

/// The arguments of `flowjo.import`.
#[derive(Debug, Clone, Deserialize)]
pub struct ImportArgs {
    /// The `.wsp` file.
    pub path: PathBuf,
    /// More folders to look for the FCS files in.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    /// A FlowGo workspace file to create and import into. Without it the
    /// import goes into the open workspace.
    #[serde(default)]
    pub target: Option<PathBuf>,
}

/// One population of a sample in a FlowJo workspace.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WspPopulationRow {
    /// Its name.
    pub name: String,
    /// How many populations it is gated through: 0 for one gated from all
    /// events.
    pub depth: usize,
    /// `polygon`, `rectangle`, `range`, `ellipse`, `not`, `and`, `or` or
    /// `other`.
    pub kind: &'static str,
    /// The event count FlowJo stored.
    pub count: Option<u64>,
    /// Why FlowGo leaves the population out, when it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// One sample of a FlowJo workspace, and where its FCS file is.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WspSampleRow {
    /// FlowJo's `sampleID`.
    pub id: String,
    /// The name FlowJo shows.
    pub name: String,
    /// The number of events FlowJo stored.
    pub events: Option<u64>,
    /// The well, when FlowJo copied one from the file.
    pub well: Option<String>,
    /// The plate, when FlowJo copied one from the file.
    pub plate: Option<String>,
    /// `recorded` when the file is where FlowJo last saw it, `found` when
    /// it was found somewhere else, `ambiguous` when several different
    /// files fit equally well, `missing` when none fits.
    pub link: &'static str,
    /// The file that was found.
    pub file: Option<String>,
    /// Where FlowJo last saw the file.
    pub recorded: String,
    /// The sample's gating tree, a parent before its children.
    pub populations: Vec<WspPopulationRow>,
}

/// One group of a FlowJo workspace.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WspGroupRow {
    /// The group's name.
    pub name: String,
    /// The number of samples in it.
    pub samples: usize,
}

/// What a FlowJo workspace holds and where its FCS files are, before
/// anything is imported.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WspPreview {
    /// The `.wsp` file.
    pub path: String,
    /// Its name without the folder and the extension.
    pub name: String,
    /// The FlowJo version that wrote it.
    pub version: Option<String>,
    /// Its size in bytes.
    pub bytes: u64,
    /// The samples, in FlowJo's order.
    pub samples: Vec<WspSampleRow>,
    /// The groups.
    pub groups: Vec<WspGroupRow>,
    /// Samples whose FCS file was found.
    pub found: usize,
    /// Samples whose FCS file was not found.
    pub missing: usize,
    /// Samples that several different files fit equally well.
    pub ambiguous: usize,
    /// The populations of all samples together.
    pub populations: usize,
    /// The populations FlowGo cannot evaluate yet and would leave out.
    pub left_out: usize,
    /// The compensation and spectral matrices.
    pub matrices: usize,
    /// The tables of the table editor.
    pub tables: usize,
    /// The layouts.
    pub layouts: usize,
    /// The folders that were searched for FCS files.
    pub searched: Vec<String>,
    /// A FlowGo workspace file next to the `.wsp` file that does not exist
    /// yet, to import into.
    pub suggested: String,
}

/// One imported sample.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportedSample {
    /// The sample's id in the FlowGo workspace.
    pub sample: u64,
    /// FlowJo's `sampleID`.
    pub wsp: String,
}

/// What an import did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportReport {
    /// The FlowJo workspace's name.
    pub workspace: String,
    /// The ids of the new samples, in the order they were added.
    pub added: Vec<u64>,
    /// The new samples with the FlowJo sample each came from.
    pub links: Vec<ImportedSample>,
    /// The samples that were left out, by name, and why.
    pub skipped: Vec<Skipped>,
    /// The populations that were imported.
    pub populations: usize,
    /// The axis scales that were imported.
    pub scales: usize,
    /// The matrices that were imported.
    pub matrices: usize,
    /// The groups that were imported.
    pub groups: usize,
    /// The layouts that were imported.
    pub layouts: usize,
    /// The tables of the table editor that were imported.
    pub tables: usize,
    /// What was left out, one line each, up to a limit: the populations
    /// FlowGo cannot evaluate yet, and what of the groups and layouts
    /// could not come in.
    pub left_out: Vec<String>,
    /// How many lines there are in all.
    pub left_out_total: usize,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// A FlowJo workspace that was read, with the FCS files that were found.
pub(crate) struct Loaded {
    pub(crate) workspace: Workspace,
    pub(crate) files: Vec<PathBuf>,
    pub(crate) links: Vec<Link>,
    pub(crate) searched: Vec<String>,
}

pub(crate) fn load(path: &Path, folders: &[PathBuf]) -> Result<Loaded, AppError> {
    if !path.is_file() {
        return Err(AppError::not_found(format!("{} was not found.", path.display())));
    }
    let workspace = read_file(path).map_err(|e| unreadable(path, &e))?;
    let (files, searched) = candidates(&workspace, path, folders);
    let links = relink(&workspace.samples, &identities(&files));
    Ok(Loaded {
        workspace,
        files,
        links,
        searched,
    })
}

fn kind_name(kind: &PopulationKind) -> &'static str {
    match kind {
        PopulationKind::Gate(def) => match &def.shape {
            GateShape::Polygon { .. } => "polygon",
            GateShape::Rectangle { dimensions } if dimensions.len() == 1 => "range",
            GateShape::Rectangle { .. } => "rectangle",
            GateShape::Ellipse { .. } => "ellipse",
            GateShape::Other { .. } => "other",
        },
        PopulationKind::Not(_) => "not",
        PopulationKind::And(_) => "and",
        PopulationKind::Or(_) => "or",
        PopulationKind::Other(_) => "other",
    }
}

/// The binder's notes about populations it left out, without the ones about
/// statistics, which are not imported.
fn population_notes(binding: &Binding) -> impl Iterator<Item = &String> {
    binding.notes.iter().filter(|note| note.starts_with("population"))
}

fn rows(sample: &Sample, binding: &Binding) -> Vec<WspPopulationRow> {
    let mut reasons = population_notes(binding);
    let mut depths: Vec<usize> = Vec::with_capacity(sample.populations.len());
    sample
        .populations
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let depth = node
                .parent
                .and_then(|parent| depths.get(parent))
                .map_or(0, |above| above + 1);
            depths.push(depth);
            let problem = match binding.population_ids.get(i) {
                Some(Some(_)) => None,
                _ => Some(reasons.next().map_or_else(
                    || "FlowGo cannot evaluate it yet.".to_owned(),
                    |note| match note.split_once("left out: ") {
                        Some((_, why)) => format!("Left out: {why}."),
                        None => note.clone(),
                    },
                )),
            };
            WspPopulationRow {
                name: node.name.clone(),
                depth,
                kind: kind_name(&node.kind),
                count: node.count,
                problem,
            }
        })
        .collect()
}

/// A workspace file next to `wsp` that does not exist yet.
fn suggested(wsp: &Path) -> PathBuf {
    let folder = wsp.parent().unwrap_or_else(|| Path::new("."));
    let name = stem(wsp);
    let mut path = folder.join(format!("{name}.{}", crate::WORKSPACE_EXTENSION));
    let mut number = 2;
    while path.exists() {
        path = folder.join(format!("{name} {number}.{}", crate::WORKSPACE_EXTENSION));
        number += 1;
    }
    path
}

#[derive(Debug)]
struct ImportSample {
    item: Inspected,
    wsp_id: String,
    /// Each population with its place in the FlowJo sample's populations.
    populations: Vec<(usize, StoredDraft)>,
    scales: Vec<(String, Scale)>,
    /// The sample's matrix, as an index into the command's matrices.
    matrix: Option<usize>,
}

/// Adds the samples of a FlowJo workspace with their gates, scales and
/// matrices, and its groups and layouts, as one step of undo.
#[derive(Debug)]
struct ImportWorkspace {
    origin: OriginRecord,
    matrices: Vec<SpilloverMatrix>,
    samples: Vec<ImportSample>,
    groups: Vec<ImportGroup>,
    layouts: Vec<ImportLayout>,
    /// Each new table, with its link to FlowJo's table.
    tables: Vec<(TableRecord, super::tables::TableLink)>,
}

impl Command for ImportWorkspace {
    fn kind(&self) -> &str {
        "flowjo.import"
    }

    fn label(&self) -> String {
        format!("Import FlowJo workspace {}", self.origin.name)
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        let origin = edit.new_id();
        edit.put(
            ORIGIN_KIND,
            &origin.to_string(),
            &serde_json::to_vec(&self.origin)?,
        )?;
        let mut matrices: BTreeMap<usize, MatrixId> = BTreeMap::new();
        let mut sample_of: HashMap<&str, (u64, &SampleRecord)> = HashMap::new();
        let mut populations: HashMap<&str, BTreeMap<usize, PopulationId>> = HashMap::new();
        for sample in &self.samples {
            if !edit.contains(PANEL_KIND, &sample.item.sample.panel)? {
                edit.put(PANEL_KIND, &sample.item.sample.panel, &sample.item.panel_bytes)?;
            }
            let id = edit.new_id();
            let tree = id.to_string();
            edit.put(SAMPLE_KIND, &tree, &serde_json::to_vec(&sample.item.sample)?)?;

            let ids = put_populations(edit, &tree, &sample.populations)?;
            for (parameter, scale) in &sample.scales {
                edit.put(SCALE_KIND, &scale_key(&tree, parameter), &scale.to_bytes())?;
            }
            let mut assigned = None;
            if let Some(index) = sample.matrix.filter(|index| *index < self.matrices.len()) {
                let matrix = match matrices.get(&index) {
                    Some(matrix) => *matrix,
                    None => {
                        let matrix = MatrixId(edit.new_id());
                        edit.put(
                            MATRIX_KIND,
                            &matrix_key(matrix),
                            &matrix_to_bytes(&self.matrices[index]),
                        )?;
                        matrices.insert(index, matrix);
                        matrix
                    }
                };
                edit.put(SAMPLE_MATRIX_KIND, &tree, &assignment_to_bytes(matrix))?;
                assigned = Some(matrix.0);
            }
            let link = SampleLink {
                v: 1,
                origin,
                sample: sample.wsp_id.clone(),
                populations: ids.iter().map(|(index, id)| (id.0, *index)).collect(),
                matrix: assigned,
            };
            edit.put(LINK_KIND, &tree, &serde_json::to_vec(&link)?)?;
            sample_of.insert(sample.wsp_id.as_str(), (id, &sample.item.sample));
            populations.insert(sample.wsp_id.as_str(), ids);
        }
        put_groups(edit, origin, &self.groups, &sample_of)?;
        put_layouts(edit, origin, &self.layouts, &sample_of, &populations)?;
        for (table, link) in &self.tables {
            let id = edit.new_id();
            crate::tables::put(edit, id, table)?;
            let link = super::tables::TableLink {
                origin,
                ..link.clone()
            };
            edit.put(
                super::tables::TABLE_LINK_KIND,
                &id.to_string(),
                &serde_json::to_vec(&link)?,
            )?;
        }
        Ok(())
    }
}

/// Writes the populations of one tree, each under a new id, and returns
/// the id each place in FlowJo's list was given.
///
/// A population names its parent and operands by their place in that
/// list; a parent comes before its children, so each has its id by the
/// time it is named. One whose parent or operand was left out is left out
/// too. `tree` is a sample's id, or any other key of a
/// `flowgo_analysis` tree.
pub(crate) fn put_populations(
    edit: &mut Edit<'_>,
    tree: &str,
    populations: &[(usize, StoredDraft)],
) -> Result<BTreeMap<usize, PopulationId>, CommandError> {
    let mut ids: BTreeMap<usize, PopulationId> = BTreeMap::new();
    for (index, draft) in populations {
        let Some(stored) = draft.stored(|at| ids.get(&at).copied()) else {
            continue;
        };
        let made = PopulationId(edit.new_id());
        edit.put(POPULATION_KIND, &population_key(tree, made), &stored.to_bytes())?;
        ids.insert(*index, made);
    }
    Ok(ids)
}

/// What the import stores for one sample of a FlowJo workspace.
pub(crate) struct Bound {
    /// The populations FlowGo can evaluate, each with its place in the
    /// sample's populations, on parameter names.
    pub(crate) populations: Vec<(usize, StoredDraft)>,
    /// The axis scales, by parameter name.
    pub(crate) scales: Vec<(String, Scale)>,
    /// One line for each population that is left out.
    pub(crate) notes: Vec<String>,
}

/// Turns one sample of the workspace into what the import stores for it.
pub(crate) fn bound(workspace: &Workspace, sample: &Sample, binder: &mut Binder) -> Bound {
    let names = workspace.parameter_names(sample);
    let binding = binder.bind(sample, &names);
    let mut notes: Vec<String> = population_notes(&binding).cloned().collect();
    let index_of: HashMap<PopulationId, usize> = binding
        .population_ids
        .iter()
        .enumerate()
        .filter_map(|(index, id)| id.map(|id| (id, index)))
        .collect();
    let place = |id: &PopulationId| index_of.get(id).copied();
    let mut populations = Vec::new();
    for (index, node) in sample.populations.iter().enumerate() {
        let Some(population) = binding
            .population_ids
            .get(index)
            .copied()
            .flatten()
            .and_then(|id| binding.tree.get(id))
        else {
            continue;
        };
        let rule = match &population.rule {
            Rule::Gate(gate) => match NamedRule::gate(gate.clone(), &names) {
                Ok(rule) => Some(DraftRule::Gate(rule)),
                Err(e) => {
                    notes.push(format!("population \"{}\" left out: {e}", node.name));
                    None
                }
            },
            Rule::Not(of) => place(of).map(DraftRule::Not),
            Rule::And(all) => all
                .iter()
                .map(place)
                .collect::<Option<Vec<_>>>()
                .map(DraftRule::And),
            Rule::Or(any) => any
                .iter()
                .map(place)
                .collect::<Option<Vec<_>>>()
                .map(DraftRule::Or),
        };
        if let Some(rule) = rule {
            populations.push((
                index,
                StoredDraft {
                    name: node.name.clone(),
                    parent: node.parent,
                    rule,
                },
            ));
        }
    }
    let mut scales: BTreeMap<String, Scale> = BTreeMap::new();
    for axis in &sample.transforms {
        // An axis FlowGo has no scale for keeps FlowGo's default.
        if let Ok(scale) = binder.scale(&axis.transform) {
            scales.insert(axis.parameter.to_string(), scale);
        }
    }
    Bound {
        populations,
        scales: scales.into_iter().collect(),
        notes,
    }
}

/// A population of a FlowJo sample as FlowGo stores it, except that it
/// names other populations by their place in FlowJo's list and not by id.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StoredDraft {
    pub(crate) name: String,
    pub(crate) parent: Option<usize>,
    pub(crate) rule: DraftRule,
}

/// The rule of a [`StoredDraft`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DraftRule {
    Gate(NamedRule),
    Not(usize),
    And(Vec<usize>),
    Or(Vec<usize>),
}

impl StoredDraft {
    /// The population as stored, with the ids `id_of` gives for places.
    /// `None` when a population it names has no id.
    pub(crate) fn stored(&self, id_of: impl Fn(usize) -> Option<PopulationId>) -> Option<StoredPopulation> {
        let operands = |all: &[usize]| all.iter().map(|at| id_of(*at)).collect::<Option<Vec<_>>>();
        let rule = match &self.rule {
            DraftRule::Gate(rule) => rule.clone(),
            DraftRule::Not(of) => NamedRule::boolean(Rule::Not(id_of(*of)?)).ok()?,
            DraftRule::And(all) => NamedRule::boolean(Rule::And(operands(all)?)).ok()?,
            DraftRule::Or(any) => NamedRule::boolean(Rule::Or(operands(any)?)).ok()?,
        };
        Some(StoredPopulation {
            name: self.name.clone(),
            parent: match self.parent {
                Some(parent) => Some(id_of(parent)?),
                None => None,
            },
            rule,
        })
    }
}

impl Session {
    /// Reads a FlowJo workspace and finds the FCS file of each sample.
    /// Nothing is changed.
    pub fn flowjo_inspect(&self, arguments: &InspectArgs) -> Result<WspPreview, AppError> {
        let loaded = load(&arguments.path, &arguments.folders)?;
        let workspace = &loaded.workspace;
        let beside = arguments.path.parent().unwrap_or_else(|| Path::new("."));
        let mut binder = Binder::new();
        let (mut found, mut missing, mut ambiguous, mut populations, mut left_out) = (0, 0, 0, 0, 0);
        let mut samples = Vec::with_capacity(workspace.samples.len());
        for (sample, link) in workspace.samples.iter().zip(&loaded.links) {
            let recorded = super::locate::uri_path(&sample.uri, beside);
            let (link, file) = match link {
                Link::Found { file, .. } => {
                    found += 1;
                    let file = &loaded.files[*file];
                    let kind = if recorded.as_ref() == Some(file) {
                        "recorded"
                    } else {
                        "found"
                    };
                    (kind, Some(file.display().to_string()))
                }
                Link::Ambiguous(_) => {
                    ambiguous += 1;
                    ("ambiguous", None)
                }
                Link::Missing => {
                    missing += 1;
                    ("missing", None)
                }
            };
            let binding = binder.bind(sample, &workspace.parameter_names(sample));
            let rows = rows(sample, &binding);
            populations += rows.len();
            left_out += rows.iter().filter(|row| row.problem.is_some()).count();
            samples.push(WspSampleRow {
                id: sample.id.clone(),
                name: sample.name.clone(),
                events: sample.event_count,
                well: sample.identity.well.clone(),
                plate: sample
                    .identity
                    .plate_name
                    .clone()
                    .or_else(|| sample.identity.plate.clone()),
                link,
                file,
                recorded: recorded.map_or_else(|| sample.uri.clone(), |path| path.display().to_string()),
                populations: rows,
            });
        }
        Ok(WspPreview {
            path: arguments.path.display().to_string(),
            name: stem(&arguments.path),
            version: workspace.flowjo_version().map(str::to_owned),
            bytes: workspace.source_len,
            samples,
            groups: workspace
                .groups
                .iter()
                .map(|group| WspGroupRow {
                    name: group.name.clone(),
                    samples: group.sample_ids.len(),
                })
                .collect(),
            found,
            missing,
            ambiguous,
            populations,
            left_out,
            matrices: workspace.matrices.len(),
            tables: workspace.tables().len(),
            layouts: workspace.layouts().len(),
            searched: loaded.searched,
            suggested: suggested(&arguments.path).display().to_string(),
        })
    }

    /// Imports a FlowJo workspace: its samples whose FCS files are found,
    /// with their gates, axis scales and matrices, as one step of undo.
    ///
    /// With a `target` a new FlowGo workspace is made first and the import
    /// goes into it; otherwise it goes into the open workspace. A sample
    /// whose file is not found, or whose data is already in the workspace,
    /// is left out and reported. The FlowJo file is only read.
    pub fn flowjo_import(&self, arguments: &ImportArgs) -> Result<ImportReport, AppError> {
        match &arguments.target {
            Some(target) if target.exists() => {
                return Err(AppError::new(
                    "exists",
                    format!(
                        "{} already exists. Open it, or choose another name. FlowGo does not replace a workspace.",
                        file_name(target)
                    ),
                ));
            }
            None if self.lock().is_none() => return Err(AppError::no_workspace()),
            _ => {}
        }

        // Everything slow happens before the workspace is locked.
        let loaded = load(&arguments.path, &arguments.folders)?;
        let workspace = &loaded.workspace;
        let mut skipped = Vec::new();
        let mut wanted = Vec::new();
        let mut files = Vec::new();
        for (index, (sample, link)) in workspace.samples.iter().zip(&loaded.links).enumerate() {
            let reason = match link {
                Link::Found { file, .. } => {
                    wanted.push(index);
                    files.push(loaded.files[*file].clone());
                    continue;
                }
                Link::Ambiguous(_) => {
                    "Several different FCS files fit it equally well, so FlowGo did not pick one."
                }
                Link::Missing => "Its FCS file was not found.",
            };
            skipped.push(Skipped {
                path: sample.name.clone(),
                reason: reason.into(),
            });
        }
        let inspected = each_file(&files, inspect, || {
            Err(AppError::internal(
                "The file could not be read because of a fault in FlowGo.",
            ))
        });

        let mut binder = Binder::new();
        let mut left_out = Vec::new();
        let mut left_out_total = 0;
        let mut samples = Vec::new();
        for (index, result) in wanted.into_iter().zip(inspected) {
            let sample = &workspace.samples[index];
            let item = match result {
                Ok(item) => item,
                Err(e) => {
                    skipped.push(Skipped {
                        path: sample.name.clone(),
                        reason: e.message,
                    });
                    continue;
                }
            };
            let Bound {
                populations,
                scales,
                notes,
            } = bound(workspace, sample, &mut binder);
            left_out_total += notes.len();
            for note in notes {
                if left_out.len() < NOTE_LIMIT {
                    left_out.push(format!("{}: {note}", sample.name));
                }
            }
            samples.push(ImportSample {
                item,
                wsp_id: sample.id.clone(),
                populations,
                scales,
                matrix: sample.matrix,
            });
        }

        if let Some(target) = &arguments.target {
            self.create_workspace(target)?;
        }
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let mut known: HashSet<String> = open.samples.values().map(|s| s.source.clone()).collect();
        samples.retain(|sample| {
            let new = known.insert(sample.item.sample.source.clone());
            if !new {
                skipped.push(Skipped {
                    path: sample.item.sample.name.clone(),
                    reason: "It is already in the workspace.".into(),
                });
            }
            new
        });

        let mut report = ImportReport {
            workspace: stem(&arguments.path),
            added: Vec::new(),
            links: Vec::new(),
            skipped,
            populations: 0,
            scales: 0,
            matrices: 0,
            groups: 0,
            layouts: 0,
            tables: 0,
            left_out,
            left_out_total,
            state: open.state()?,
        };
        if samples.is_empty() {
            return Ok(report);
        }
        let usable: HashSet<&str> = samples.iter().map(|sample| sample.wsp_id.as_str()).collect();
        let (groups, notes) = import_groups(workspace, &usable, &mut binder);
        report.left_out_total += notes.len();
        for note in notes {
            if report.left_out.len() < NOTE_LIMIT {
                report.left_out.push(note);
            }
        }
        // The layouts an earlier import of this file brought in, which
        // are not made a second time.
        let wsp_path = arguments.path.display().to_string();
        let mut already: HashSet<usize> = HashSet::new();
        let mut links: Vec<(String, LayoutLink)> = Vec::new();
        open.file.for_each(LAYOUT_LINK_KIND, |id, bytes| {
            if let Ok(link) = serde_json::from_slice::<LayoutLink>(bytes) {
                links.push((id.to_owned(), link));
            }
        })?;
        for (id, link) in links {
            let same_file = open
                .file
                .get(ORIGIN_KIND, &link.origin.to_string())?
                .and_then(|bytes| serde_json::from_slice::<OriginRecord>(&bytes).ok())
                .is_some_and(|origin| origin.path == wsp_path);
            if same_file && open.file.get(LAYOUT_KIND, &id)?.is_some() {
                already.insert(link.place);
            }
        }
        let stored: HashMap<&str, BTreeSet<usize>> = samples
            .iter()
            .map(|sample| (sample.wsp_id.as_str(), stored_places(&sample.populations)))
            .collect();
        let (layouts, notes) = import_layouts(workspace, &stored, &already);
        report.left_out_total += notes.len();
        for note in notes {
            if report.left_out.len() < NOTE_LIMIT {
                report.left_out.push(note);
            }
        }
        // FlowJo's tables, by name; a table of the same name already in the
        // workspace, as from an earlier import of this file, is kept.
        let mut table_names: HashSet<String> = crate::tables::stored(open)?
            .into_values()
            .map(|table| table.name)
            .collect();
        let mut tables = Vec::new();
        let mut links = super::tables::links_of(0, workspace).into_iter();
        for table in workspace.tables() {
            let link = links.next();
            let import = table.definition();
            for column in &import.left_out {
                report.left_out_total += 1;
                if report.left_out.len() < NOTE_LIMIT {
                    report.left_out.push(format!(
                        "Table {}: column {} ({}).",
                        import.definition.name, column.name, column.why
                    ));
                }
            }
            if table_names.insert(import.definition.name.clone()) {
                if let Some(link) = link {
                    tables.push((TableRecord::from_definition(&import.definition), link));
                }
            }
        }
        let command = ImportWorkspace {
            origin: OriginRecord {
                v: 1,
                path: wsp_path,
                name: stem(&arguments.path),
                bytes: workspace.source_len,
            },
            matrices: workspace.matrices.iter().map(|m| m.matrix.clone()).collect(),
            samples,
            groups,
            layouts,
            tables,
        };
        if let Some(step) = run(open, |file| file.execute(&command))? {
            for change in step.changes.iter().filter(|c| c.effect == Effect::Created) {
                match change.kind.as_str() {
                    SAMPLE_KIND => report.added.extend(change.id.parse::<u64>().ok()),
                    POPULATION_KIND => report.populations += 1,
                    SCALE_KIND => report.scales += 1,
                    MATRIX_KIND => report.matrices += 1,
                    GROUP_KIND => report.groups += 1,
                    LAYOUT_KIND => report.layouts += 1,
                    TABLE_KIND => report.tables += 1,
                    _ => {}
                }
            }
            report.added.sort_unstable();
            for id in &report.added {
                if let Some(bytes) = open.file.get(LINK_KIND, &id.to_string())? {
                    let link: SampleLink = serde_json::from_slice(&bytes)?;
                    report.links.push(ImportedSample {
                        sample: *id,
                        wsp: link.sample,
                    });
                }
            }
        }
        report.state = open.state()?;
        Ok(report)
    }
}
