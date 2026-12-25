//! The gates, scales and matrices of a workspace in memory, kept in step
//! with the workspace file.
//!
//! The file is the truth. A [`Model`] is what it holds, decoded, and it
//! follows the file one [`Step`] at a time: after a command, an undo or a
//! redo, [`Model::apply`] reads again exactly the objects the step
//! changed and says which samples to evaluate again.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use flowgo_comp::SpilloverMatrix;
use flowgo_gate::{GatingTree, ParameterId, Population, PopulationId, Scale, Scales};
use flowgo_journal::{Step, WorkspaceFile};

use crate::error::AnalysisError;
use crate::stored::{
    MATRIX_KIND, MatrixId, POPULATION_KIND, Populations, SAMPLE_MATRIX_KIND, SCALE_KIND, StoredPopulation,
    check_tree_key, decode_assignment, decode_matrix, decode_population, dependency_order, parse_matrix_key,
    parse_population_key, parse_scale_key,
};

/// What a step changed, as [`Model::apply`] reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// The trees to evaluate again, each once, in order: the ones whose
    /// populations or scales changed, the ones that were given another
    /// matrix, and every one that uses a matrix that changed.
    pub trees: Vec<String>,
    /// The matrices that were added, changed or removed, in order.
    pub matrices: Vec<MatrixId>,
}

impl Changes {
    /// True when the step changed nothing this crate stores.
    pub fn is_empty(&self) -> bool {
        self.trees.is_empty() && self.matrices.is_empty()
    }
}

/// Why a stored population is not in a sample's gating tree.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unresolved {
    /// Its gate is on a parameter of this name, and the sample has none.
    MissingParameter(String),
    /// Its gate is on a parameter of this name, and the tree has no axis
    /// scale for it.
    MissingScale(String),
    /// It names a population that is not stored.
    MissingPopulation(PopulationId),
    /// It is gated from, or names, a population that is itself not in the
    /// tree.
    DependsOn(PopulationId),
    /// The gating engine refused it, with the engine's reason.
    Refused(String),
}

/// One stored tree, fitted to one sample by [`TreeDef::resolve`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resolved {
    /// The populations that can be evaluated on the sample, parents and
    /// boolean operands first, with gates on the sample's own parameter
    /// positions.
    pub tree: GatingTree,
    /// The tree's scales, by the sample's parameter positions.
    pub scales: Scales,
    /// The stored populations that are not in `tree`, and why.
    pub unresolved: BTreeMap<PopulationId, Unresolved>,
}

/// A stored scale and the bytes it was read from, which are its key in
/// the model's table of shared scales.
#[derive(Debug, Clone, PartialEq)]
struct HeldScale {
    bytes: Vec<u8>,
    scale: Scale,
}

/// The stored populations and scales of one tree, by name, as the
/// workspace file holds them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TreeDef {
    populations: Populations,
    scales: BTreeMap<String, HeldScale>,
}

impl TreeDef {
    /// A stored population.
    pub fn population(&self, id: PopulationId) -> Option<&StoredPopulation> {
        self.populations.get(&id)
    }

    /// Every stored population, in order of id, which is the order they
    /// were made in.
    pub fn populations(&self) -> impl Iterator<Item = (PopulationId, &StoredPopulation)> {
        self.populations.iter().map(|(id, population)| (*id, population))
    }

    /// The stored scale of the parameter of this name.
    pub fn scale(&self, parameter: &str) -> Option<&Scale> {
        self.scales.get(parameter).map(|held| &held.scale)
    }

    /// Every stored scale with its parameter's name, in order of name.
    pub fn scales(&self) -> impl Iterator<Item = (&str, &Scale)> {
        self.scales
            .iter()
            .map(|(parameter, held)| (parameter.as_str(), &held.scale))
    }

    /// The tree with the gates and the axis of the parameter `from` on `to`
    /// instead, for a reader that does not know `from`. An axis that `to`
    /// has of its own gives way to that of `from`, on which the gates count.
    pub fn with_parameter(&self, from: &str, to: &str) -> TreeDef {
        let mut tree = self.clone();
        if let Some(held) = tree.scales.remove(from) {
            tree.scales.insert(to.to_owned(), held);
        }
        for population in tree.populations.values_mut() {
            population.rule.rename(from, to);
        }
        tree
    }

    /// True when nothing is stored for the tree.
    pub fn is_empty(&self) -> bool {
        self.populations.is_empty() && self.scales.is_empty()
    }

    /// Fits the tree to a sample whose parameters are `names`, in the
    /// sample's order ([`sample_parameters`](crate::sample_parameters)).
    ///
    /// This never fails. A population whose gate is on a parameter the
    /// sample does not have, or that has no scale, is left out of the
    /// tree together with everything that depends on it, and listed in
    /// [`Resolved::unresolved`]. The rest of the tree still evaluates.
    pub fn resolve(&self, names: &[String]) -> Resolved {
        let mut positions: HashMap<&str, ParameterId> = HashMap::new();
        for (position, name) in names.iter().enumerate() {
            positions.entry(name.as_str()).or_insert(position);
        }
        let mut resolved = Resolved::default();
        for (parameter, held) in &self.scales {
            if let Some(position) = positions.get(parameter.as_str()) {
                // Scales share their tables, so this copies a pointer.
                resolved.scales.set(*position, held.scale.clone());
            }
        }
        let (order, stuck) = dependency_order(&self.populations);
        for id in order {
            let population = &self.populations[&id];
            let unresolved = &resolved.unresolved;
            let why = if let Some(other) = population
                .depends_on()
                .find(|other| unresolved.contains_key(other))
            {
                Some(Unresolved::DependsOn(other))
            } else if let Some(why) =
                population
                    .rule
                    .parameters()
                    .iter()
                    .find_map(|name| match positions.get(name.as_str()) {
                        None => Some(Unresolved::MissingParameter(name.clone())),
                        Some(position) if resolved.scales.get(*position).is_none() => {
                            Some(Unresolved::MissingScale(name.clone()))
                        }
                        Some(_) => None,
                    })
            {
                Some(why)
            } else {
                match population.rule.on(|name| positions.get(name).copied()) {
                    Err(name) => Some(Unresolved::MissingParameter(name.to_owned())),
                    Ok(rule) => resolved
                        .tree
                        .insert(Population {
                            id,
                            name: population.name.clone(),
                            parent: population.parent,
                            rule,
                        })
                        .err()
                        .map(|refused| Unresolved::Refused(refused.to_string())),
                }
            };
            if let Some(why) = why {
                resolved.unresolved.insert(id, why);
            }
        }
        let stuck: BTreeSet<PopulationId> = stuck.into_iter().collect();
        for id in &stuck {
            let population = &self.populations[id];
            let why = match population
                .depends_on()
                .find(|other| !self.populations.contains_key(other))
            {
                Some(missing) => Unresolved::MissingPopulation(missing),
                // What is left waits on another population that has no
                // place, or on itself.
                None => Unresolved::DependsOn(
                    population
                        .depends_on()
                        .find(|other| stuck.contains(other))
                        .unwrap_or(*id),
                ),
            };
            resolved.unresolved.insert(*id, why);
        }
        resolved
    }
}

/// The scales in use, each built once however many trees hold it.
/// Building the table of a biexponential scale is slow next to reading
/// its settings, and the samples of a plate usually share their scales.
#[derive(Debug, Default, PartialEq)]
struct Shared {
    /// By the scale's bytes: the scale, and how many trees hold it.
    by_bytes: HashMap<Vec<u8>, (Scale, usize)>,
}

impl Shared {
    fn get(&self, bytes: &[u8]) -> Option<&Scale> {
        self.by_bytes.get(bytes).map(|(scale, _)| scale)
    }

    fn hold(&mut self, held: &HeldScale) {
        match self.by_bytes.get_mut(&held.bytes) {
            Some((_, holders)) => *holders += 1,
            None => {
                self.by_bytes.insert(held.bytes.clone(), (held.scale.clone(), 1));
            }
        }
    }

    fn release(&mut self, held: &HeldScale) {
        if let Some((_, holders)) = self.by_bytes.get_mut(&held.bytes) {
            *holders -= 1;
            if *holders == 0 {
                self.by_bytes.remove(&held.bytes);
            }
        }
    }
}

/// One object of the file, decoded and ready to go into the model.
/// `None` is an object that is gone.
enum Staged {
    Population {
        tree: String,
        id: PopulationId,
        value: Option<StoredPopulation>,
    },
    Scale {
        tree: String,
        parameter: String,
        value: Option<HeldScale>,
    },
    Matrix {
        id: MatrixId,
        value: Option<SpilloverMatrix>,
    },
    Assignment {
        tree: String,
        value: Option<MatrixId>,
    },
}

/// Every gating tree, scale and matrix of a workspace, as the workspace
/// file holds them.
#[derive(Debug, Default, PartialEq)]
pub struct Model {
    trees: BTreeMap<String, TreeDef>,
    matrices: BTreeMap<MatrixId, SpilloverMatrix>,
    assigned: BTreeMap<String, MatrixId>,
    shared: Shared,
}

impl Model {
    /// Reads every population, scale, matrix and matrix assignment of a
    /// workspace file.
    ///
    /// # Errors
    ///
    /// [`AnalysisError::Stored`], naming the object, when one cannot be
    /// read. Nothing is loaded then: an edit made on a workspace that was
    /// only partly loaded could lose what was left out.
    /// [`AnalysisError::Journal`] when the file itself cannot be read.
    pub fn load(file: &WorkspaceFile) -> Result<Model, AnalysisError> {
        let mut model = Model::default();
        let mut staged = Vec::new();
        let mut built = HashMap::new();
        for kind in [POPULATION_KIND, SCALE_KIND, MATRIX_KIND, SAMPLE_MATRIX_KIND] {
            let mut failed = None;
            file.for_each(kind, |id, bytes| {
                if failed.is_none() {
                    match model.stage(kind, id, Some(bytes), &mut built) {
                        Ok(object) => staged.extend(object),
                        Err(error) => failed = Some(error),
                    }
                }
            })?;
            if let Some(error) = failed {
                return Err(error);
            }
        }
        let mut changes = ChangeSet::default();
        for object in staged {
            model.commit(object, &mut changes);
        }
        Ok(model)
    }

    /// Brings the model up to date with a step the file just took: a
    /// command, an undo or a redo, all alike. Every object the step
    /// changed is read again from the file.
    ///
    /// # Errors
    ///
    /// As for [`Model::load`]. The model is then as it was before the
    /// call, which is behind the file: load it again.
    pub fn apply(&mut self, file: &WorkspaceFile, step: &Step) -> Result<Changes, AnalysisError> {
        let mut staged = Vec::new();
        let mut built = HashMap::new();
        for change in &step.changes {
            let bytes = file.get(&change.kind, &change.id)?;
            staged.extend(self.stage(&change.kind, &change.id, bytes.as_deref(), &mut built)?);
        }
        let mut changes = ChangeSet::default();
        for object in staged {
            self.commit(object, &mut changes);
        }
        for matrix in &changes.matrices {
            let users = self.assigned.iter().filter(|(_, assigned)| *assigned == matrix);
            changes.trees.extend(users.map(|(tree, _)| tree.clone()));
        }
        Ok(Changes {
            trees: changes.trees.into_iter().collect(),
            matrices: changes.matrices.into_iter().collect(),
        })
    }

    /// Decodes one object without changing the model. `Ok(None)` is an
    /// object of a kind this crate does not own. `built` holds the scales
    /// built so far in this pass, so that equal ones are built once.
    fn stage(
        &self,
        kind: &str,
        id: &str,
        bytes: Option<&[u8]>,
        built: &mut HashMap<Vec<u8>, Scale>,
    ) -> Result<Option<Staged>, AnalysisError> {
        let stored = |why: String| AnalysisError::Stored {
            kind: kind.to_owned(),
            id: id.to_owned(),
            why,
        };
        // An object that is gone and has an id that is not ours was never
        // in the model, so there is nothing to take out.
        let foreign = || match bytes {
            Some(_) => Err(stored("its id is not one FlowGo writes".into())),
            None => Ok(None),
        };
        Ok(Some(match kind {
            POPULATION_KIND => {
                let Some((tree, population)) = parse_population_key(id) else {
                    return foreign();
                };
                Staged::Population {
                    tree: tree.to_owned(),
                    id: population,
                    value: bytes.map(decode_population).transpose().map_err(stored)?,
                }
            }
            SCALE_KIND => {
                let Some((tree, parameter)) = parse_scale_key(id) else {
                    return foreign();
                };
                let value = match bytes {
                    None => None,
                    Some(bytes) => {
                        let scale = match self.shared.get(bytes).or_else(|| built.get(bytes)) {
                            Some(scale) => scale.clone(),
                            None => {
                                let scale = Scale::from_bytes(bytes).map_err(|e| stored(e.to_string()))?;
                                built.insert(bytes.to_vec(), scale.clone());
                                scale
                            }
                        };
                        Some(HeldScale {
                            bytes: bytes.to_vec(),
                            scale,
                        })
                    }
                };
                Staged::Scale {
                    tree: tree.to_owned(),
                    parameter: parameter.to_owned(),
                    value,
                }
            }
            MATRIX_KIND => {
                let Some(matrix) = parse_matrix_key(id) else {
                    return foreign();
                };
                Staged::Matrix {
                    id: matrix,
                    value: bytes.map(decode_matrix).transpose().map_err(stored)?,
                }
            }
            SAMPLE_MATRIX_KIND => {
                if check_tree_key(id).is_err() {
                    return foreign();
                }
                Staged::Assignment {
                    tree: id.to_owned(),
                    value: bytes.map(decode_assignment).transpose().map_err(stored)?,
                }
            }
            _ => return Ok(None),
        }))
    }

    /// Puts one decoded object into the model, or takes it out.
    fn commit(&mut self, object: Staged, changes: &mut ChangeSet) {
        let tree = match object {
            Staged::Population { tree, id, value } => {
                let def = self.trees.entry(tree.clone()).or_default();
                match value {
                    Some(population) => def.populations.insert(id, population),
                    None => def.populations.remove(&id),
                };
                tree
            }
            Staged::Scale {
                tree,
                parameter,
                value,
            } => {
                let def = self.trees.entry(tree.clone()).or_default();
                let before = match value {
                    Some(held) => {
                        self.shared.hold(&held);
                        def.scales.insert(parameter, held)
                    }
                    None => def.scales.remove(&parameter),
                };
                if let Some(before) = before {
                    self.shared.release(&before);
                }
                tree
            }
            Staged::Matrix { id, value } => {
                match value {
                    Some(matrix) => self.matrices.insert(id, matrix),
                    None => self.matrices.remove(&id),
                };
                changes.matrices.insert(id);
                return;
            }
            Staged::Assignment { tree, value } => {
                match value {
                    Some(matrix) => self.assigned.insert(tree.clone(), matrix),
                    None => self.assigned.remove(&tree),
                };
                changes.trees.insert(tree);
                return;
            }
        };
        // A tree with nothing stored is not kept, so that a model that
        // followed the file equals one loaded from it.
        if self.trees.get(&tree).is_some_and(TreeDef::is_empty) {
            self.trees.remove(&tree);
        }
        changes.trees.insert(tree);
    }

    /// The stored populations and scales of a tree, or `None` when
    /// nothing is stored for it.
    pub fn tree(&self, tree: &str) -> Option<&TreeDef> {
        self.trees.get(tree)
    }

    /// Every tree that has something stored, in order of key.
    pub fn trees(&self) -> impl Iterator<Item = (&str, &TreeDef)> {
        self.trees.iter().map(|(tree, def)| (tree.as_str(), def))
    }

    /// [`TreeDef::resolve`] for a tree by its key. A tree with nothing
    /// stored resolves to an empty tree.
    pub fn resolve(&self, tree: &str, names: &[String]) -> Resolved {
        self.trees
            .get(tree)
            .map_or_else(Resolved::default, |def| def.resolve(names))
    }

    /// A stored matrix.
    pub fn matrix(&self, id: MatrixId) -> Option<&SpilloverMatrix> {
        self.matrices.get(&id)
    }

    /// Every stored matrix, in order of id.
    pub fn matrices(&self) -> impl Iterator<Item = (MatrixId, &SpilloverMatrix)> {
        self.matrices.iter().map(|(id, matrix)| (*id, matrix))
    }

    /// The matrix a sample uses, if it uses one.
    pub fn matrix_of(&self, tree: &str) -> Option<MatrixId> {
        self.assigned.get(tree).copied()
    }

    /// The samples that use a matrix, in order of key.
    pub fn assigned_to(&self, matrix: MatrixId) -> impl Iterator<Item = &str> {
        self.assigned
            .iter()
            .filter(move |(_, assigned)| **assigned == matrix)
            .map(|(tree, _)| tree.as_str())
    }
}

/// What a pass over staged objects touched.
#[derive(Default)]
struct ChangeSet {
    trees: BTreeSet<String>,
    matrices: BTreeSet<MatrixId>,
}
