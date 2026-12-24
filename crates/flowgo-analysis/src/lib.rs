//! Where FlowGo's gating engine meets its event cache.
//!
//! `flowgo-gate` decides which events are in a population, and reads its
//! events through a trait so that it knows nothing about files.
//! `flowgo-cache` holds events on disk in columns and lets them into
//! memory one window at a time under a fixed budget. This crate joins the
//! two:
//!
//! * [`CacheSource`] is the engine's view of one sample: the columns of
//!   its FCS file, and the compensated or unmixed parameters of its
//!   matrix, read block by block from the cache. It holds no values, so
//!   gating a sample takes the same memory whatever the sample's size.
//! * [`Evaluations`] keeps the latest evaluation of every sample that has
//!   been looked at, charged to the same [`MemoryBudget`], and brings one
//!   up to date after an edit by computing only what the edit changed.
//! * The commands and the [`Model`] keep gates, scales and matrices in
//!   the workspace file, where every edit can be undone. See
//!   [Saving edits](#saving-edits).
//!
//! ```no_run
//! use std::time::Duration;
//!
//! use flowgo_analysis::{CacheSource, Evaluations, gate_parameters};
//! use flowgo_cache::{CacheConfig, EventCache, MemoryBudget, SourceId};
//! use flowgo_fcs::FcsFile;
//! use flowgo_gate::{Gate, GatingTree, PopulationId, Scale, Scales};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let budget = MemoryBudget::default(); // 2 GiB for everything
//! let cache = EventCache::open("D:/flowgo-cache", CacheConfig::default(), &budget)?;
//! let evaluations = Evaluations::new(&budget, Duration::from_secs(10));
//!
//! let file = FcsFile::open("A01-Sample_001.fcs")?;
//! let id = SourceId::of(&file)?;
//!
//! let scales = Scales::new()
//!     .with(0, Scale::linear(0.0, 262_144.0)?)
//!     .with(1, Scale::linear(0.0, 262_144.0)?);
//! let cells = PopulationId(1);
//! let outline = vec![[40_000.0, 20_000.0], [80_000.0, 20_000.0], [80_000.0, 60_000.0]];
//! let mut tree = GatingTree::new();
//! tree.add_gate(cells, "Cells", None, Gate::polygon(0, 1, outline))?;
//!
//! // Only the two parameters the gate is on are copied into the cache.
//! let mut source = CacheSource::for_sample(&cache, &file, id, None, &gate_parameters(&tree), 1.0)?;
//! let (evaluation, _) = evaluations.evaluate("A01", &tree, &scales, &mut source)?;
//! println!("{:?} cells", evaluation.count(cells));
//!
//! // After an edit, the same call computes only what the edit changed.
//! tree.set_name(cells, "Live cells")?;
//! let (_, update) = evaluations.evaluate("A01", &tree, &scales, &mut source)?;
//! assert!(update.recomputed.is_empty());
//! # Ok(())
//! # }
//! ```
//!
//! # When a matrix changes
//!
//! A compensated parameter is a cache column filed under a hash of the
//! arithmetic that produces it (see `flowgo-comp`). A [`CacheSource`]
//! passes that identity on to the engine as the parameter's
//! [fingerprint](flowgo_gate::EventSource::fingerprint). So after a matrix
//! is edited, a source made with the new matrix makes
//! [`Evaluations::evaluate`] compute again exactly the gates on the
//! parameters whose values changed, and the populations below them.
//!
//! # Saving edits
//!
//! Gates, axis scales and matrices live in the workspace file
//! (`flowgo-journal`), one small object each, and change only through the
//! commands of this crate, so every edit is on disk when it returns and
//! can be undone:
//!
//! * [`AddPopulation`], [`SetRule`], [`RenamePopulation`] and
//!   [`RemovePopulation`] edit one population of a sample's tree.
//!   [`SetScale`] sets the axis scale of one parameter.
//! * [`PutMatrix`], [`RemoveMatrix`] and [`AssignMatrix`] store matrices
//!   and say which sample uses which.
//! * [`CopyTree`] applies one sample's gates to others, [`RemoveTree`]
//!   clears a sample, and [`Batch`] makes several commands one step.
//!
//! A stored gate names its parameters, not their positions, so it fits
//! every sample that has parameters of those names ([`NamedRule`]).
//!
//! A [`Model`] is the file's gates, scales and matrices in memory. After
//! a command, an undo or a redo it reads again what the step changed and
//! names the samples to evaluate again:
//!
//! ```no_run
//! use flowgo_analysis::{AddPopulation, Model, NamedRule, created_populations};
//! use flowgo_gate::Gate;
//! use flowgo_journal::WorkspaceFile;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut file = WorkspaceFile::open("D:/experiment.flowgo")?;
//! let mut model = Model::load(&file)?;
//!
//! // The sample's parameter names, in the sample's order.
//! let names = vec!["FSC-A".to_owned(), "SSC-A".to_owned()];
//! let outline = vec![[40_000.0, 20_000.0], [80_000.0, 20_000.0], [80_000.0, 60_000.0]];
//! let add = AddPopulation {
//!     tree: "7".into(), // the sample's id in the workspace
//!     name: "Cells".into(),
//!     parent: None,
//!     rule: NamedRule::gate(Gate::polygon(0, 1, outline), &names)?,
//! };
//! if let Some(step) = file.execute(&add)? {
//!     let cells = created_populations(&step)[0].1;
//!     for tree in model.apply(&file, &step)?.trees {
//!         let resolved = model.resolve(&tree, &names);
//!         // resolved.tree and resolved.scales go to Evaluations::evaluate.
//!         assert!(resolved.tree.get(cells).is_some() || resolved.unresolved.contains_key(&cells));
//!     }
//! }
//! if let Some(step) = file.undo()? {
//!     model.apply(&file, &step)?; // the population is gone again
//! }
//! # Ok(())
//! # }
//! ```
//!
//! [`MemoryBudget`]: flowgo_cache::MemoryBudget

mod bytes;
mod commands;
mod error;
mod evaluations;
mod formula;
mod model;
mod source;
mod stored;

pub use commands::{
    AddChain, AddPopulation, AssignMatrix, Batch, CopiedPopulation, CopyTree, PutMatrix, RemoveMatrix,
    RemovePopulation, RemoveTree, RenamePopulation, SetRule, SetScale, SyncTree, own_populations,
};
pub use error::AnalysisError;
pub use evaluations::{Evaluations, Held};
pub use formula::{BoundFormula, Formula, FormulaWork, WorkedStep};
pub use model::{Changes, Model, Resolved, TreeDef, Unresolved};
pub use source::{CacheSource, DERIVED_BLOCK, gate_parameters, sample_parameters};
pub use stored::{
    MATRIX_KIND, MatrixId, NamedRule, POPULATION_KIND, SAMPLE_MATRIX_KIND, SCALE_KIND, StoredPopulation,
    assignment_from_bytes, assignment_to_bytes, check_tree_key, created_matrices, created_populations,
    matrix_from_bytes, matrix_key, matrix_to_bytes, parse_matrix_key, parse_population_key, parse_scale_key,
    population_key, scale_key,
};
