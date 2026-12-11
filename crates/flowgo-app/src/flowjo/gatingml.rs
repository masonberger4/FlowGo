//! Gating-ML 2.0 import and export in the app.
//!
//! `gatingml.export` writes one sample's gating tree, its axis scales and
//! its matrix as a Gating-ML 2.0 document; `gatingml.import` reads such a
//! document and adds its gates to one or more samples, with the axis scales
//! the gates were drawn on, as one step of undo. The document itself is
//! made and read by [`flowgo_wsp::gatingml`]; this module moves its gating
//! tree in and out of the workspace by going through the same FlowJo model
//! that the FlowJo open and save use.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flowgo_analysis::{POPULATION_KIND, SCALE_KIND, scale_key};
use flowgo_gate::Scale;
use flowgo_journal::{Command, CommandError, Edit, Effect};
use flowgo_wsp::{AxisTransform, Binder, Matrix, ParameterName, Sample, Span, Workspace, gatingml};
use serde::{Deserialize, Serialize};

use super::export::{nodes_of, transform_of};
use super::import::{StoredDraft, bound, put_populations};
use crate::error::{AppError, file_name};
use crate::session::{Session, WorkspaceState, run};

/// The arguments of `gatingml.export`.
#[derive(Debug, Clone, Deserialize)]
pub struct GatingMlExportArgs {
    /// The sample whose gating tree is written.
    pub sample: u64,
    /// The file to write. `.xml` is added when it has no extension.
    pub path: PathBuf,
}

/// What `gatingml.export` wrote.
#[derive(Debug, Clone, Serialize)]
pub struct GatingMlExported {
    /// The file written.
    pub path: PathBuf,
    /// Its size in bytes.
    pub bytes: u64,
    /// The populations in the document.
    pub populations: usize,
    /// One line for each population that is not in it, with the reason.
    pub left_out: Vec<String>,
    /// Things to know about the document, such as a biexponential axis
    /// written as a Logicle.
    pub notes: Vec<String>,
}

/// The arguments of `gatingml.import`.
#[derive(Debug, Clone, Deserialize)]
pub struct GatingMlImportArgs {
    /// The Gating-ML 2.0 file.
    pub path: PathBuf,
    /// The samples that get the gates.
    pub samples: Vec<u64>,
}

/// What `gatingml.import` added.
#[derive(Debug, Clone, Serialize)]
pub struct GatingMlImported {
    /// The populations added, over all samples.
    pub populations: usize,
    /// The axis scales set, over all samples.
    pub scales: usize,
    /// One line for each gate that was not added, with the reason.
    pub left_out: Vec<String>,
    /// Things to know, such as compensation the document carries.
    pub notes: Vec<String>,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// The gates of one sample, ready to store.
#[derive(Debug)]
struct Target {
    tree: String,
    populations: Vec<(usize, StoredDraft)>,
    scales: Vec<(String, Scale)>,
}

/// Adds the gates of a Gating-ML document to samples, as one step of undo.
#[derive(Debug)]
struct ImportGatingMl {
    name: String,
    targets: Vec<Target>,
}

impl Command for ImportGatingMl {
    fn kind(&self) -> &str {
        "gatingml.import"
    }

    fn label(&self) -> String {
        format!("Import Gating-ML {}", self.name)
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        for target in &self.targets {
            put_populations(edit, &target.tree, &target.populations)?;
            for (parameter, scale) in &target.scales {
                edit.put(SCALE_KIND, &scale_key(&target.tree, parameter), &scale.to_bytes())?;
            }
        }
        Ok(())
    }
}

fn with_extension(path: &Path) -> PathBuf {
    if path.extension().is_none() {
        path.with_extension("xml")
    } else {
        path.to_path_buf()
    }
}

impl Session {
    /// Writes one sample's gating tree as a Gating-ML 2.0 file.
    pub fn gatingml_export(&self, arguments: &GatingMlExportArgs) -> Result<GatingMlExported, AppError> {
        if arguments.path.as_os_str().is_empty() {
            return Err(AppError::invalid("The export needs a file name."));
        }
        let (name, nodes, unwritten, transforms, matrix) = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            let record = open
                .samples
                .get(&arguments.sample)
                .ok_or_else(|| AppError::not_found(format!("There is no sample {}.", arguments.sample)))?;
            let key = arguments.sample.to_string();
            let def = open.model.tree(&key);
            let (nodes, unwritten) = def.map(|def| nodes_of(def, &HashMap::new())).unwrap_or_default();
            let transforms: Vec<AxisTransform> = def
                .map(|def| {
                    def.scales()
                        .map(|(parameter, scale)| AxisTransform {
                            parameter: Arc::from(parameter),
                            transform: transform_of(scale),
                            span: Span::default(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let matrix = open
                .model
                .matrix_of(&key)
                .and_then(|id| open.model.matrix(id))
                .cloned();
            (record.name.clone(), nodes, unwritten, transforms, matrix)
        };
        if nodes.is_empty() && unwritten.is_empty() {
            return Err(AppError::invalid(format!(
                "{name} has no gates yet, so there is nothing to export."
            )));
        }

        let written = gatingml::write(&nodes, &transforms, matrix.as_ref());
        let mut left_out: Vec<String> = unwritten
            .into_iter()
            .map(|(population, why)| format!("{population}: {why}"))
            .collect();
        left_out.extend(written.left_out.iter().map(|l| format!("{}: {}", l.what, l.why)));
        let populations = nodes.len() - written.left_out.len().min(nodes.len());

        let path = with_extension(&arguments.path);
        let part = path.with_extension("xml.part");
        let not_written = |e: &dyn std::fmt::Display| {
            AppError::new("io", format!("{} could not be written: {e}", file_name(&path)))
        };
        let done = File::create(&part)
            .and_then(|mut out| {
                out.write_all(written.xml.as_bytes())?;
                out.sync_all()
            })
            .and_then(|()| fs::rename(&part, &path));
        if let Err(error) = done {
            let _ = fs::remove_file(&part);
            return Err(not_written(&error));
        }
        Ok(GatingMlExported {
            bytes: fs::metadata(&path).map_or(0, |meta| meta.len()),
            path,
            populations,
            left_out,
            notes: written.notes,
        })
    }

    /// Reads a Gating-ML 2.0 file and adds its gates to samples, with the
    /// axis scales they were drawn on, as one step of undo. A gate on a
    /// parameter a sample does not have is left out for that sample.
    pub fn gatingml_import(&self, arguments: &GatingMlImportArgs) -> Result<GatingMlImported, AppError> {
        if arguments.samples.is_empty() {
            return Err(AppError::invalid("Choose at least one sample for the gates."));
        }
        let file = File::open(&arguments.path).map_err(|e| {
            AppError::new(
                "io",
                format!("{} could not be opened: {e}", file_name(&arguments.path)),
            )
        })?;
        let document = gatingml::read(BufReader::new(file)).map_err(|e| {
            AppError::new(
                "unreadable",
                format!(
                    "{} is not a Gating-ML 2.0 file FlowGo can read: {e}",
                    file_name(&arguments.path)
                ),
            )
        })?;
        let mut left_out: Vec<String> = document
            .left_out
            .iter()
            .map(|l| format!("{}: {}", l.what, l.why))
            .collect();
        let mut notes = document.notes.clone();
        if !document.matrices.is_empty() {
            notes.push(
                "The file's compensation matrix was not applied; gates on compensated parameters use each sample's own matrix."
                    .into(),
            );
        }

        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let mut binder = Binder::new();
        let mut targets = Vec::new();
        for id in &arguments.samples {
            let record = open
                .samples
                .get(id)
                .ok_or_else(|| AppError::not_found(format!("There is no sample {id}.")))?;
            let panel = open.panels.get(&record.panel).ok_or_else(|| {
                AppError::not_found(format!("The parameter list of {} is missing.", record.name))
            })?;
            let key = id.to_string();
            let matrix = open
                .model
                .matrix_of(&key)
                .and_then(|m| open.model.matrix(m))
                .cloned();
            let parameters: Vec<ParameterName> = panel
                .parameters
                .iter()
                .map(|p| ParameterName {
                    name: Arc::from(p.name.as_str()),
                    label: Arc::from(p.label.as_deref().unwrap_or("")),
                })
                .collect();
            let workspace = Workspace {
                matrices: matrix
                    .into_iter()
                    .map(|matrix| Matrix {
                        matrix,
                        id: None,
                        listed: false,
                        span: Span::default(),
                    })
                    .collect(),
                ..Workspace::default()
            };
            let sample = Sample {
                id: key.clone(),
                name: record.name.clone(),
                file_parameter_count: parameters.len(),
                parameters: parameters.into(),
                transforms: document.transforms.clone(),
                matrix: (!workspace.matrices.is_empty()).then_some(0),
                populations: document.populations.clone(),
                ..Sample::default()
            };
            let found = bound(&workspace, &sample, &mut binder);
            left_out.extend(found.notes.iter().map(|note| format!("{}: {note}", record.name)));
            targets.push(Target {
                tree: key,
                populations: found.populations,
                scales: found.scales,
            });
        }

        let mut report = GatingMlImported {
            populations: 0,
            scales: 0,
            left_out,
            notes,
            state: open.state()?,
        };
        if targets.iter().all(|t| t.populations.is_empty()) {
            return Err(AppError::invalid(format!(
                "No gate in {} fits the chosen samples. {}",
                file_name(&arguments.path),
                report.left_out.first().cloned().unwrap_or_default()
            )));
        }
        let command = ImportGatingMl {
            name: file_name(&arguments.path),
            targets,
        };
        if let Some(step) = run(open, |file| file.execute(&command))? {
            let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
            for change in step.changes.iter().filter(|c| c.effect == Effect::Created) {
                *by_kind.entry(change.kind.as_str()).or_default() += 1;
            }
            report.populations = by_kind.get(POPULATION_KIND).copied().unwrap_or(0);
            report.scales = step.changes.iter().filter(|c| c.kind == SCALE_KIND).count();
        }
        report.state = open.state()?;
        Ok(report)
    }
}
