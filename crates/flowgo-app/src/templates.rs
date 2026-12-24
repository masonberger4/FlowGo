//! Workspace templates, as FlowJo's "Save as Template" and starting a
//! workspace from one.
//!
//! A template is a workspace file with no samples in it. It keeps what can
//! be used again on other samples:
//!
//! - the groups, with their rules but without the samples put in or taken
//!   out by hand, which belong to the old samples;
//! - each group's own gates, axis scales and compensation (the trees whose
//!   key is `group:<id>`), and the rule behind a gate that an automatic one
//!   was copied from, without the name of its sample;
//! - the compensation and unmixing matrices;
//! - the derived parameters;
//! - the layouts, in a form that names no sample: each layer names its
//!   population by its path of names and waits for samples to show (see
//!   `template_layouts`).
//!
//! Everything about the samples themselves is left out: the samples, their
//! own gates and scales, keyword edits, embeddings, the record of the
//! controls a matrix was made from and the links to a FlowJo workspace.
//!
//! Starting a workspace from a template copies these into a new workspace
//! file in one step of undo. Samples added to it later join the live groups
//! whose rules they fit and get those groups' gates, as in any workspace, so
//! a template does what FlowJo's does. In the same step the template's
//! layouts are placed on samples that have the populations they show. Any workspace file can be used as a
//! template: the same filter is applied when one is read.
//!
//! Object ids are kept as they are, so a gate's parent and a group's tree
//! still match; the new file is first told to give out no id at or below
//! the highest one copied.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use flowgo_analysis::{
    MATRIX_KIND, POPULATION_KIND, SAMPLE_MATRIX_KIND, SCALE_KIND, parse_population_key, parse_scale_key,
};
use flowgo_journal::{Command, CommandError, Edit, WorkspaceFile};
use serde::{Deserialize, Serialize};

use crate::derived::DERIVED_KIND;
use crate::error::{AppError, file_name};
use crate::gate_copies::for_template;
use crate::groups::{GROUP_KIND, GroupRecord};
use crate::session::{Session, WorkspaceState, same_file};
use crate::template_layouts::{TEMPLATE_LAYOUT_KIND, template_layouts};

/// The file extension of a FlowGo template, without the dot.
pub const TEMPLATE_EXTENSION: &str = "flowgot";

/// The start of the key of a group's own gating tree.
const GROUP_TREE: &str = "group:";

/// Arguments of `templates.save`.
#[derive(Debug, Clone, Deserialize)]
pub struct SaveTemplate {
    /// Where to write the template. A file already there is replaced.
    pub path: PathBuf,
}

/// Arguments of `templates.create`.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateFromTemplate {
    /// The template, or any FlowGo workspace used as one.
    pub template: PathBuf,
    /// The new workspace file. It must not exist yet.
    pub path: PathBuf,
}

/// What a template holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TemplateCounts {
    /// Groups.
    pub groups: usize,
    /// Gates in the groups' own trees.
    pub populations: usize,
    /// Compensation and unmixing matrices.
    pub matrices: usize,
    /// Derived parameters.
    pub derived: usize,
    /// Layouts.
    pub layouts: usize,
}

/// The reply to `templates.save`.
#[derive(Debug, Clone, Serialize)]
pub struct TemplateSaved {
    /// The template file written.
    pub path: String,
    /// What it holds.
    pub counts: TemplateCounts,
}

/// The reply to `templates.create`.
#[derive(Debug, Clone, Serialize)]
pub struct TemplateApplied {
    /// What the new workspace got from the template.
    pub counts: TemplateCounts,
    /// The new workspace, which is now the open one.
    pub state: WorkspaceState,
}

/// One object to copy.
struct Record {
    kind: &'static str,
    id: String,
    value: Vec<u8>,
}

/// The objects of a workspace that a template keeps, and the highest id
/// among them.
struct Contents {
    records: Vec<Record>,
    highest: u64,
    counts: TemplateCounts,
}

/// Whether a tree key is a group's own tree.
fn group_tree(tree: &str) -> bool {
    tree.strip_prefix(GROUP_TREE)
        .is_some_and(|id| id.parse::<u64>().is_ok())
}

/// The group id in a group tree's key.
fn group_of(tree: &str) -> Option<u64> {
    tree.strip_prefix(GROUP_TREE)?.parse().ok()
}

/// What a template keeps of `file`. `template` is its name, when a workspace
/// starts from it.
fn contents(file: &WorkspaceFile, template: Option<&str>) -> Result<Contents, AppError> {
    let mut records = Vec::new();
    let mut highest = 0_u64;
    let mut counts = TemplateCounts::default();
    let mut bad = None;
    let mut groups = BTreeMap::new();
    let mut gates = Vec::new();

    file.for_each(GROUP_KIND, |id, bytes| {
        let (Ok(number), Ok(mut group)) = (id.parse::<u64>(), serde_json::from_slice::<GroupRecord>(bytes))
        else {
            bad = Some(format!("group {id}"));
            return;
        };
        group.included.clear();
        group.excluded.clear();
        match serde_json::to_vec(&group) {
            Ok(value) => {
                groups.insert(number, group);
                highest = highest.max(number);
                counts.groups += 1;
                records.push(Record {
                    kind: GROUP_KIND,
                    id: id.to_owned(),
                    value,
                });
            }
            Err(_) => bad = Some(format!("group {id}")),
        }
    })?;
    file.for_each(POPULATION_KIND, |id, bytes| {
        let Some((tree, population)) = parse_population_key(id) else {
            return;
        };
        if group_tree(tree) {
            highest = highest.max(population.0).max(group_of(tree).unwrap_or(0));
            counts.populations += 1;
            records.push(Record {
                kind: POPULATION_KIND,
                id: id.to_owned(),
                value: bytes.to_vec(),
            });
            gates.push((id.to_owned(), bytes.to_vec()));
        }
    })?;
    let mut kept = BTreeSet::new();
    for (key, bytes) in &gates {
        for (kind, id, value) in for_template(file, key, bytes, template)? {
            // The key of a rule's record names a sample and a population of
            // the old workspace: the new one must not give those ids out.
            if let Some((tree, population)) = parse_population_key(&id) {
                highest = highest.max(population.0).max(tree.parse().unwrap_or(0));
            }
            if kept.insert((kind, id.clone())) {
                records.push(Record { kind, id, value });
            }
        }
    }
    file.for_each(SCALE_KIND, |id, bytes| {
        if parse_scale_key(id).is_some_and(|(tree, _)| group_tree(tree)) {
            records.push(Record {
                kind: SCALE_KIND,
                id: id.to_owned(),
                value: bytes.to_vec(),
            });
        }
    })?;
    file.for_each(SAMPLE_MATRIX_KIND, |id, bytes| {
        if group_tree(id) {
            records.push(Record {
                kind: SAMPLE_MATRIX_KIND,
                id: id.to_owned(),
                value: bytes.to_vec(),
            });
        }
    })?;
    file.for_each(MATRIX_KIND, |id, bytes| {
        if let Ok(number) = id.parse::<u64>() {
            highest = highest.max(number);
        }
        counts.matrices += 1;
        records.push(Record {
            kind: MATRIX_KIND,
            id: id.to_owned(),
            value: bytes.to_vec(),
        });
    })?;
    file.for_each(DERIVED_KIND, |id, bytes| {
        if let Ok(number) = id.parse::<u64>() {
            highest = highest.max(number);
        }
        counts.derived += 1;
        records.push(Record {
            kind: DERIVED_KIND,
            id: id.to_owned(),
            value: bytes.to_vec(),
        });
    })?;

    for (id, value) in template_layouts(file, &groups)? {
        if let Ok(number) = id.parse::<u64>() {
            highest = highest.max(number);
        }
        counts.layouts += 1;
        records.push(Record {
            kind: TEMPLATE_LAYOUT_KIND,
            id,
            value,
        });
    }

    if let Some(what) = bad {
        return Err(AppError::new(
            "damaged",
            format!(
                "{} holds a {what} that this FlowGo cannot read.",
                file_name(file.path())
            ),
        ));
    }
    Ok(Contents {
        records,
        highest,
        counts,
    })
}

/// Puts a template's objects into a workspace that has none of them yet.
struct PutTemplate<'a> {
    contents: &'a Contents,
    label: String,
}

impl Command for PutTemplate<'_> {
    fn kind(&self) -> &str {
        "template.apply"
    }

    fn label(&self) -> String {
        self.label.clone()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        // Ids are copied as they are, so the file must not give them out
        // again for a new sample, gate or matrix.
        while edit.new_id() < self.contents.highest {}
        for record in &self.contents.records {
            edit.put(record.kind, &record.id, &record.value)?;
        }
        Ok(())
    }
}

/// A file name in the same folder as `path`, for writing before a rename.
fn temporary(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".tmp");
    path.with_file_name(name)
}

/// Writes `contents` into a new workspace file at `path`, which must not
/// exist, as one step of undo.
fn write_new(path: &Path, contents: &Contents, label: String) -> Result<(), AppError> {
    let mut file = WorkspaceFile::open(path)?;
    let result = file.execute(&PutTemplate { contents, label });
    let closed = file.close();
    result?;
    closed?;
    Ok(())
}

impl Session {
    /// Writes the open workspace's groups, their gates and compensation,
    /// the matrices and the derived parameters to a template file, without
    /// any sample. The open workspace is not changed.
    pub fn save_template(&self, arguments: &SaveTemplate) -> Result<TemplateSaved, AppError> {
        let path = &arguments.path;
        let contents = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            if same_file(open.file.path(), path) {
                return Err(AppError::invalid(
                    "A template cannot replace the open workspace. Choose another name.",
                ));
            }
            contents(&open.file, None)?
        };
        // Written under another name and renamed, so a failure part way
        // leaves any template that was there before.
        let temp = temporary(path);
        let _ = fs::remove_file(&temp);
        let written = write_new(&temp, &contents, "Save as template".to_owned()).and_then(|()| {
            fs::rename(&temp, path)
                .map_err(|e| AppError::new("io", format!("{} cannot be written: {e}", path.display())))
        });
        if let Err(error) = written {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        Ok(TemplateSaved {
            path: path.display().to_string(),
            counts: contents.counts,
        })
    }

    /// Creates a workspace file from a template and opens it. The template
    /// is only read; a file already at `path` is never replaced.
    pub fn create_from_template(&self, arguments: &CreateFromTemplate) -> Result<TemplateApplied, AppError> {
        let CreateFromTemplate { template, path } = arguments;
        if !template.is_file() {
            return Err(AppError::not_found(format!(
                "{} was not found.",
                template.display()
            )));
        }
        if path.exists() {
            return Err(AppError::new(
                "exists",
                format!(
                    "{} already exists. Open it, or choose another name. FlowGo does not replace a workspace.",
                    file_name(path)
                ),
            ));
        }
        let name = template_name(template);
        let open_now = self
            .lock()
            .as_ref()
            .is_some_and(|open| same_file(open.file.path(), template));
        let contents = if open_now {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            contents(&open.file, Some(&name))?
        } else {
            let file = WorkspaceFile::open(template)?;
            let read = contents(&file, Some(&name));
            let _ = file.close();
            read?
        };
        let label = format!("Start from template {name}");
        if let Err(error) = write_new(path, &contents, label) {
            let _ = fs::remove_file(path);
            return Err(error);
        }
        let state = self.open_file(path)?;
        Ok(TemplateApplied {
            counts: contents.counts,
            state,
        })
    }
}

/// A template's name: its file name without the extension.
fn template_name(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| file_name(path), |stem| stem.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_trees_are_told_from_sample_trees() {
        assert!(group_tree("group:12"));
        assert!(!group_tree("12"));
        assert!(!group_tree("group:"));
        assert!(!group_tree("group:x"));
        assert_eq!(group_of("group:7"), Some(7));
    }

    #[test]
    fn the_temporary_file_sits_next_to_the_target() {
        let path = Path::new("/a/b/Plate.flowgot");
        assert_eq!(temporary(path), Path::new("/a/b/Plate.flowgot.tmp"));
    }
}
