//! The edits to gates, scales and matrices, each one step of undo.
//!
//! Every type here is a `flowgo_journal::Command`: hand it to
//! `WorkspaceFile::execute`, and pass the `Step` that comes back to
//! [`Model::apply`](crate::Model::apply). A command checks what it is
//! asked against the file as it is at that moment, and a refused command
//! leaves the file untouched.
//!
//! The populations of one tree may only name each other: a parent and the
//! populations of a boolean rule are always in the same tree.

use std::collections::{BTreeMap, BTreeSet};

use flowgo_comp::SpilloverMatrix;
use flowgo_gate::{PopulationId, Scale};
use flowgo_journal::{Command, CommandError, Edit};

use crate::error::AnalysisError;
use crate::model::TreeDef;
use crate::stored::{
    MATRIX_KIND, MatrixId, NamedRule, POPULATION_KIND, Populations, SAMPLE_MATRIX_KIND, SCALE_KIND,
    StoredPopulation, assignment_to_bytes, check_tree_key, decode_assignment, decode_population,
    dependency_order, matrix_key, matrix_to_bytes, parse_population_key, parse_scale_key, population_key,
    scale_key,
};

fn refuse(why: impl Into<String>) -> CommandError {
    Box::new(AnalysisError::Invalid(why.into()))
}

fn unreadable(kind: &str, id: &str, why: String) -> CommandError {
    Box::new(AnalysisError::Stored {
        kind: kind.to_owned(),
        id: id.to_owned(),
        why,
    })
}

fn read_population(
    edit: &Edit<'_>,
    tree: &str,
    id: PopulationId,
) -> Result<Option<StoredPopulation>, CommandError> {
    let key = population_key(tree, id);
    let Some(bytes) = edit.get(POPULATION_KIND, &key)? else {
        return Ok(None);
    };
    let population = decode_population(&bytes).map_err(|why| unreadable(POPULATION_KIND, &key, why))?;
    Ok(Some(population))
}

fn existing_population(
    edit: &Edit<'_>,
    tree: &str,
    id: PopulationId,
) -> Result<StoredPopulation, CommandError> {
    read_population(edit, tree, id)?.ok_or_else(|| {
        refuse(format!(
            "there is no population {} in the gating tree {tree}",
            id.0
        ))
    })
}

/// Refuses unless every one of `needed` is a population of `tree`.
fn require_populations(
    edit: &Edit<'_>,
    tree: &str,
    needed: impl IntoIterator<Item = PopulationId>,
) -> Result<(), CommandError> {
    for id in needed {
        if !edit.contains(POPULATION_KIND, &population_key(tree, id))? {
            return Err(refuse(format!(
                "population {} is not in the gating tree {tree}, so nothing there can be gated from it",
                id.0
            )));
        }
    }
    Ok(())
}

/// The ids of every stored population, by tree.
fn population_ids(edit: &Edit<'_>) -> Result<BTreeMap<String, Vec<PopulationId>>, CommandError> {
    let mut by_tree: BTreeMap<String, Vec<PopulationId>> = BTreeMap::new();
    for key in edit.ids(POPULATION_KIND)? {
        if let Some((tree, id)) = parse_population_key(&key) {
            by_tree.entry(tree.to_owned()).or_default().push(id);
        }
    }
    Ok(by_tree)
}

fn read_populations(edit: &Edit<'_>, tree: &str, ids: &[PopulationId]) -> Result<Populations, CommandError> {
    let mut populations = Populations::new();
    for id in ids {
        if let Some(population) = read_population(edit, tree, *id)? {
            populations.insert(*id, population);
        }
    }
    Ok(populations)
}

/// The parameter names of the scales stored for `tree`.
fn scale_names(edit: &Edit<'_>, tree: &str) -> Result<Vec<String>, CommandError> {
    Ok(edit
        .ids(SCALE_KIND)?
        .iter()
        .filter_map(|key| parse_scale_key(key))
        .filter(|(of, _)| *of == tree)
        .map(|(_, parameter)| parameter.to_owned())
        .collect())
}

/// Adds a population to a tree. Its id is new, and is read from the step
/// with [`created_populations`](crate::created_populations).
#[derive(Debug, Clone, PartialEq)]
pub struct AddPopulation {
    /// The tree, which is the sample's id.
    pub tree: String,
    /// The population's name.
    pub name: String,
    /// The population it is gated from, or `None` for all events.
    pub parent: Option<PopulationId>,
    /// What selects its events.
    pub rule: NamedRule,
}

impl Command for AddPopulation {
    fn kind(&self) -> &str {
        "population.add"
    }

    fn label(&self) -> String {
        format!("Add population {}", self.name)
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        check_tree_key(&self.tree)?;
        let population = StoredPopulation {
            name: self.name.clone(),
            parent: self.parent,
            rule: self.rule.clone(),
        };
        require_populations(edit, &self.tree, population.depends_on())?;
        let id = PopulationId(edit.new_id());
        edit.put(
            POPULATION_KIND,
            &population_key(&self.tree, id),
            &population.to_bytes(),
        )?;
        Ok(())
    }
}

/// Adds a nested series of gated populations to a sample's tree: the first
/// inside `parent`, each later one inside the one before it. It is how a
/// series of automatic gates is stored, since the id of a new population is
/// only known once it is added.
///
/// Read the new ids from the step with
/// [`created_populations`](crate::created_populations): they come in the
/// order of the series.
#[derive(Debug, Clone, PartialEq)]
pub struct AddChain {
    /// The tree, which is the sample's id.
    pub tree: String,
    /// The population the first one is gated from, or `None` for all events.
    pub parent: Option<PopulationId>,
    /// The name and the rule of each population, outermost first.
    pub populations: Vec<(String, NamedRule)>,
}

impl AddChain {
    /// Adds the populations and gives their ids, in the order of the series:
    /// for a command that stores something of its own with each.
    ///
    /// # Errors
    ///
    /// As for the command itself.
    pub fn add(&self, edit: &mut Edit<'_>) -> Result<Vec<PopulationId>, CommandError> {
        check_tree_key(&self.tree)?;
        let mut parent = self.parent;
        let mut added = Vec::with_capacity(self.populations.len());
        for (name, rule) in &self.populations {
            let population = StoredPopulation {
                name: name.clone(),
                parent,
                rule: rule.clone(),
            };
            require_populations(edit, &self.tree, population.depends_on())?;
            let id = PopulationId(edit.new_id());
            edit.put(
                POPULATION_KIND,
                &population_key(&self.tree, id),
                &population.to_bytes(),
            )?;
            parent = Some(id);
            added.push(id);
        }
        Ok(added)
    }
}

impl Command for AddChain {
    fn kind(&self) -> &str {
        "population.chain"
    }

    fn label(&self) -> String {
        match self.populations.as_slice() {
            [(name, _)] => format!("Add population {name}"),
            series => format!("Add {} nested populations", series.len()),
        }
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        self.add(edit).map(|_| ())
    }
}

/// Replaces the rule of a population: a moved or redrawn gate, or other
/// operands of a boolean gate.
#[derive(Debug, Clone, PartialEq)]
pub struct SetRule {
    /// The tree, which is the sample's id.
    pub tree: String,
    /// The population.
    pub id: PopulationId,
    /// Its new rule.
    pub rule: NamedRule,
    /// True for one of many small changes in a row, such as each mouse
    /// move of a drag or each press of an arrow key: changes to the same
    /// population that follow one another are then one step of undo.
    pub nudge: bool,
}

impl Command for SetRule {
    fn kind(&self) -> &str {
        "population.rule"
    }

    fn label(&self) -> String {
        "Change gate".to_owned()
    }

    fn merge_key(&self) -> Option<String> {
        self.nudge
            .then(|| format!("population.rule|{}", population_key(&self.tree, self.id)))
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        check_tree_key(&self.tree)?;
        let mut population = existing_population(edit, &self.tree, self.id)?;
        require_populations(edit, &self.tree, self.rule.operands().iter().copied())?;
        // Everything the new operands depend on, through parents and
        // operands. Finding this population there would make it depend on
        // itself, and it could never be evaluated.
        let mut seen = BTreeSet::new();
        let mut next: Vec<PopulationId> = self.rule.operands().to_vec();
        while let Some(id) = next.pop() {
            if id == self.id {
                return Err(refuse(format!("population {} would depend on itself", self.id.0)));
            }
            if seen.insert(id)
                && let Some(other) = read_population(edit, &self.tree, id)?
            {
                next.extend(other.depends_on());
            }
        }
        population.rule = self.rule.clone();
        edit.put(
            POPULATION_KIND,
            &population_key(&self.tree, self.id),
            &population.to_bytes(),
        )?;
        Ok(())
    }
}

/// Renames a population.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamePopulation {
    /// The tree, which is the sample's id.
    pub tree: String,
    /// The population.
    pub id: PopulationId,
    /// Its new name.
    pub name: String,
}

impl Command for RenamePopulation {
    fn kind(&self) -> &str {
        "population.rename"
    }

    fn label(&self) -> String {
        format!("Rename population to {}", self.name)
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        check_tree_key(&self.tree)?;
        let mut population = existing_population(edit, &self.tree, self.id)?;
        population.name.clone_from(&self.name);
        edit.put(
            POPULATION_KIND,
            &population_key(&self.tree, self.id),
            &population.to_bytes(),
        )?;
        Ok(())
    }
}

/// Removes a population and everything that depends on it: the
/// populations gated from it, the boolean gates that name any of those,
/// and so on. One undo brings all of them back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovePopulation {
    /// The tree, which is the sample's id.
    pub tree: String,
    /// The population.
    pub id: PopulationId,
}

impl Command for RemovePopulation {
    fn kind(&self) -> &str {
        "population.remove"
    }

    fn label(&self) -> String {
        "Delete population".to_owned()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        check_tree_key(&self.tree)?;
        let ids = population_ids(edit)?.remove(&self.tree).unwrap_or_default();
        let populations = read_populations(edit, &self.tree, &ids)?;
        if !populations.contains_key(&self.id) {
            return Err(refuse(format!(
                "there is no population {} in the gating tree {}",
                self.id.0, self.tree
            )));
        }
        let mut gone = BTreeSet::from([self.id]);
        // A population can name one that was made after it, so one pass
        // in order of id may not find every dependent.
        loop {
            let before = gone.len();
            for (id, population) in &populations {
                if population.depends_on().any(|needed| gone.contains(&needed)) {
                    gone.insert(*id);
                }
            }
            if gone.len() == before {
                break;
            }
        }
        for id in gone {
            edit.delete(POPULATION_KIND, &population_key(&self.tree, id))?;
        }
        Ok(())
    }
}

/// Sets the axis scale of one parameter of a tree, or takes it away.
#[derive(Debug, Clone, PartialEq)]
pub struct SetScale {
    /// The tree, which is the sample's id.
    pub tree: String,
    /// The parameter's name, as in the FCS file or as the matrix names
    /// its output.
    pub parameter: String,
    /// The scale, or `None` to remove the stored one.
    pub scale: Option<Scale>,
    /// True for one of many small changes in a row, such as each step of
    /// a slider: changes to the same scale that follow one another are
    /// then one step of undo.
    pub nudge: bool,
}

impl Command for SetScale {
    fn kind(&self) -> &str {
        "scale.set"
    }

    fn label(&self) -> String {
        format!("Change the axis scale of {}", self.parameter)
    }

    fn merge_key(&self) -> Option<String> {
        self.nudge
            .then(|| format!("scale.set|{}", scale_key(&self.tree, &self.parameter)))
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        check_tree_key(&self.tree)?;
        if self.parameter.is_empty() {
            return Err(refuse("a scale needs the name of its parameter"));
        }
        let key = scale_key(&self.tree, &self.parameter);
        match &self.scale {
            Some(scale) => edit.put(SCALE_KIND, &key, &scale.to_bytes())?,
            None => {
                edit.delete(SCALE_KIND, &key)?;
            }
        }
        Ok(())
    }
}

/// Stores a new matrix, or replaces a stored one. A new matrix's id is
/// read from the step with [`created_matrices`](crate::created_matrices).
#[derive(Debug, Clone, PartialEq)]
pub struct PutMatrix {
    /// The matrix to replace, or `None` to store a new one.
    pub id: Option<MatrixId>,
    /// The matrix.
    pub matrix: SpilloverMatrix,
}

impl Command for PutMatrix {
    fn kind(&self) -> &str {
        "matrix.put"
    }

    fn label(&self) -> String {
        let verb = if self.id.is_some() { "Change" } else { "Add" };
        format!("{verb} matrix {}", self.matrix.name)
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        let id = match self.id {
            Some(id) if edit.contains(MATRIX_KIND, &matrix_key(id))? => id,
            Some(id) => return Err(refuse(format!("there is no matrix {}", id.0))),
            None => MatrixId(edit.new_id()),
        };
        edit.put(MATRIX_KIND, &matrix_key(id), &matrix_to_bytes(&self.matrix))?;
        Ok(())
    }
}

/// Removes a matrix. The samples that used it are left with none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveMatrix {
    /// The matrix.
    pub id: MatrixId,
}

impl Command for RemoveMatrix {
    fn kind(&self) -> &str {
        "matrix.remove"
    }

    fn label(&self) -> String {
        "Delete matrix".to_owned()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        if !edit.delete(MATRIX_KIND, &matrix_key(self.id))? {
            return Err(refuse(format!("there is no matrix {}", self.id.0)));
        }
        for tree in edit.ids(SAMPLE_MATRIX_KIND)? {
            let Some(bytes) = edit.get(SAMPLE_MATRIX_KIND, &tree)? else {
                continue;
            };
            let assigned =
                decode_assignment(&bytes).map_err(|why| unreadable(SAMPLE_MATRIX_KIND, &tree, why))?;
            if assigned == self.id {
                edit.delete(SAMPLE_MATRIX_KIND, &tree)?;
            }
        }
        Ok(())
    }
}

/// Says which matrix a sample uses, or that it uses none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignMatrix {
    /// The tree, which is the sample's id.
    pub tree: String,
    /// The matrix, or `None` for no compensation or unmixing.
    pub matrix: Option<MatrixId>,
}

impl Command for AssignMatrix {
    fn kind(&self) -> &str {
        "matrix.assign"
    }

    fn label(&self) -> String {
        match self.matrix {
            Some(_) => "Assign matrix".to_owned(),
            None => "Remove matrix from sample".to_owned(),
        }
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        check_tree_key(&self.tree)?;
        match self.matrix {
            Some(id) if edit.contains(MATRIX_KIND, &matrix_key(id))? => {
                edit.put(SAMPLE_MATRIX_KIND, &self.tree, &assignment_to_bytes(id))?;
            }
            Some(id) => return Err(refuse(format!("there is no matrix {}", id.0))),
            None => {
                edit.delete(SAMPLE_MATRIX_KIND, &self.tree)?;
            }
        }
        Ok(())
    }
}

/// One population that [`CopyTree::copy`] or [`SyncTree::sync`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiedPopulation {
    /// The population it is a copy of, in the tree copied from.
    pub source: PopulationId,
    /// The tree it is in.
    pub tree: String,
    /// The copy.
    pub id: PopulationId,
}

/// Copies the populations of one tree to other trees, as one step of
/// undo: "apply to group". Every copy gets a new id, and parents and
/// boolean operands point at the copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyTree {
    /// The tree to copy.
    pub from: String,
    /// The trees to copy it to. `from` itself and repeats are skipped.
    pub to: Vec<String>,
    /// When true, the populations a target already has are removed first,
    /// so that its tree becomes the same as `from`'s. When false, the
    /// copies are added next to them.
    pub replace: bool,
    /// When true, the axis scales of `from` are copied as well, each
    /// replacing the target's scale of the same parameter. The target's
    /// other scales stay.
    pub scales: bool,
}

impl CopyTree {
    /// Copies the populations and says which came from which: for a command
    /// that stores something of its own with each copy.
    ///
    /// # Errors
    ///
    /// As for the command itself.
    pub fn copy(&self, edit: &mut Edit<'_>) -> Result<Vec<CopiedPopulation>, CommandError> {
        let mut made = Vec::new();
        check_tree_key(&self.from)?;
        let mut targets = BTreeSet::new();
        for target in &self.to {
            check_tree_key(target)?;
            if *target != self.from {
                targets.insert(target.as_str());
            }
        }
        let ids = population_ids(edit)?;
        let source = match ids.get(&self.from) {
            Some(ids) => read_populations(edit, &self.from, ids)?,
            None => Populations::new(),
        };
        let (order, stuck) = dependency_order(&source);
        if let Some(id) = stuck.first() {
            return Err(refuse(format!(
                "population {} of the gating tree {} depends on a population that is missing, so the \
                 tree cannot be copied",
                id.0, self.from
            )));
        }
        let mut scales = Vec::new();
        if self.scales {
            for parameter in scale_names(edit, &self.from)? {
                if let Some(bytes) = edit.get(SCALE_KIND, &scale_key(&self.from, &parameter))? {
                    scales.push((parameter, bytes));
                }
            }
        }
        for target in targets {
            if self.replace {
                for id in ids.get(target).into_iter().flatten() {
                    edit.delete(POPULATION_KIND, &population_key(target, *id))?;
                }
            }
            let mut copies = BTreeMap::new();
            for id in &order {
                let original = &source[id];
                let copy = PopulationId(edit.new_id());
                let copied = |other: PopulationId| copies.get(&other).copied();
                // The order puts a population after the ones it names,
                // so each of those has its copy by now.
                let missing = || refuse(format!("population {} names one that was not copied", id.0));
                let population = StoredPopulation {
                    name: original.name.clone(),
                    parent: match original.parent {
                        Some(parent) => Some(copied(parent).ok_or_else(missing)?),
                        None => None,
                    },
                    rule: original.rule.with_operands(copied).ok_or_else(missing)?,
                };
                edit.put(
                    POPULATION_KIND,
                    &population_key(target, copy),
                    &population.to_bytes(),
                )?;
                copies.insert(*id, copy);
                made.push(CopiedPopulation {
                    source: *id,
                    tree: target.to_owned(),
                    id: copy,
                });
            }
            for (parameter, bytes) in &scales {
                edit.put(SCALE_KIND, &scale_key(target, parameter), bytes)?;
            }
        }
        Ok(made)
    }
}

impl Command for CopyTree {
    fn kind(&self) -> &str {
        "tree.copy"
    }

    fn label(&self) -> String {
        match self.to.len() {
            1 => "Apply gates to 1 sample".to_owned(),
            count => format!("Apply gates to {count} samples"),
        }
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        self.copy(edit).map(|_| ())
    }
}

/// Removes everything stored for one tree: its populations, its scales
/// and which matrix it uses. For a sample that is removed from the
/// workspace for good; one undo brings all of it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveTree {
    /// The tree, which is the sample's id.
    pub tree: String,
}

impl Command for RemoveTree {
    fn kind(&self) -> &str {
        "tree.remove"
    }

    fn label(&self) -> String {
        "Delete a sample's gates".to_owned()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        check_tree_key(&self.tree)?;
        for id in population_ids(edit)?.remove(&self.tree).unwrap_or_default() {
            edit.delete(POPULATION_KIND, &population_key(&self.tree, id))?;
        }
        for parameter in scale_names(edit, &self.tree)? {
            edit.delete(SCALE_KIND, &scale_key(&self.tree, &parameter))?;
        }
        edit.delete(SAMPLE_MATRIX_KIND, &self.tree)?;
        Ok(())
    }
}

/// Several commands as one step of undo, in order. When one of them is
/// refused, none of them happens.
pub struct Batch {
    /// What the Edit menu shows after "Undo".
    pub label: String,
    /// When set, batches with the same key that follow one another are
    /// one step of undo: a drag that moves a gate on every sample of a
    /// group, for example.
    pub merge_key: Option<String>,
    /// The commands.
    pub commands: Vec<Box<dyn Command + Send>>,
}

impl Batch {
    /// A batch that is always a step of its own.
    pub fn new(label: impl Into<String>, commands: Vec<Box<dyn Command + Send>>) -> Batch {
        Batch {
            label: label.into(),
            merge_key: None,
            commands,
        }
    }
}

impl Command for Batch {
    fn kind(&self) -> &str {
        "batch"
    }

    fn label(&self) -> String {
        self.label.clone()
    }

    fn merge_key(&self) -> Option<String> {
        self.merge_key.clone()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        self.commands.iter().try_for_each(|command| command.apply(edit))
    }
}

/// Where a population sits: the names from the top of its tree down to
/// it. Siblings that share a name are told apart by their order of id.
type NamePath = Vec<(String, usize)>;

/// The name path of every population of a tree whose parents are all in it.
fn name_paths(populations: &Populations) -> BTreeMap<PopulationId, NamePath> {
    // Siblings that share a name, numbered in order of id (the map's order).
    let mut seen: BTreeMap<(Option<PopulationId>, &str), usize> = BTreeMap::new();
    let mut place = BTreeMap::new();
    for (id, population) in populations {
        let count = seen
            .entry((population.parent, population.name.as_str()))
            .or_insert(0);
        place.insert(*id, (population.name.clone(), *count));
        *count += 1;
    }
    let mut paths = BTreeMap::new();
    for id in populations.keys() {
        let mut path = Vec::new();
        let mut at = Some(*id);
        let mut whole = true;
        while let Some(current) = at {
            match (populations.get(&current), place.get(&current)) {
                (Some(population), Some(step)) if path.len() <= populations.len() => {
                    path.push(step.clone());
                    at = population.parent;
                }
                _ => {
                    whole = false;
                    break;
                }
            }
        }
        if whole {
            path.reverse();
            paths.insert(*id, path);
        }
    }
    paths
}

/// The populations of a member's tree that its group's tree does not have
/// at the same name path: the member's own gates, which
/// [`SyncTree`] leaves out.
pub fn own_populations(member: Option<&TreeDef>, group: Option<&TreeDef>) -> Vec<PopulationId> {
    let collect = |tree: Option<&TreeDef>| -> Populations {
        tree.map(|def| {
            def.populations()
                .map(|(id, population)| (id, population.clone()))
                .collect()
        })
        .unwrap_or_default()
    };
    let members = collect(member);
    let group: BTreeSet<NamePath> = name_paths(&collect(group)).into_values().collect();
    let paths = name_paths(&members);
    members
        .keys()
        .filter(|id| paths.get(id).is_none_or(|path| !group.contains(path)))
        .copied()
        .collect()
}

/// Synchronize Gates: makes a group's own tree and the trees of its other
/// members match one member's tree after a gate of it changed, gate by
/// gate, matched by name path. A gate that keeps its place keeps its id. A
/// group gate the member no longer has (removed or renamed) is removed
/// from the others with what is gated from it. Gates of a member's own,
/// which the group did not have before the edit, stay where they are:
/// those of `from` are named in `own`, and those of the others are not at
/// a group path. A gate added in the edit goes everywhere. The member's
/// axis scales are copied too. Runs after the edit, in the same step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncTree {
    /// The member whose tree changed.
    pub from: String,
    /// The group's own tree. What it holds before the sync tells which of
    /// a member's gates are the group's.
    pub group: String,
    /// The other members.
    pub to: Vec<String>,
    /// The populations of `from` that were its own before the edit, from
    /// [`own_populations`]. They and what is gated from them are not copied.
    pub own: Vec<PopulationId>,
}

impl SyncTree {
    /// Synchronizes the trees and says which populations were added or
    /// changed, and from which: for a command that stores something of its
    /// own with each. A population that was already the same is not named.
    ///
    /// # Errors
    ///
    /// As for the command itself.
    pub fn sync(&self, edit: &mut Edit<'_>) -> Result<Vec<CopiedPopulation>, CommandError> {
        let mut made = Vec::new();
        check_tree_key(&self.from)?;
        check_tree_key(&self.group)?;
        let ids = population_ids(edit)?;
        let read = |edit: &Edit<'_>, tree: &str| match ids.get(tree) {
            Some(ids) => read_populations(edit, tree, ids),
            None => Ok(Populations::new()),
        };
        let mut source = read(edit, &self.from)?;
        // The member's own gates, and what is gated from them, stay its own.
        let mut skipped: BTreeSet<PopulationId> = self.own.iter().copied().collect();
        loop {
            let before = skipped.len();
            for (id, population) in &source {
                if population.depends_on().any(|needed| skipped.contains(&needed)) {
                    skipped.insert(*id);
                }
            }
            if skipped.len() == before {
                break;
            }
        }
        let source_paths = name_paths(&source);
        source.retain(|id, _| !skipped.contains(id));
        let (order, stuck) = dependency_order(&source);
        if !stuck.is_empty() {
            return Err(refuse(format!(
                "the gating tree {} has a population that depends on a missing one, so it cannot be \
                 synchronized",
                self.from
            )));
        }
        let wanted: BTreeSet<&NamePath> = source.keys().filter_map(|id| source_paths.get(id)).collect();
        let group_paths: BTreeSet<NamePath> = name_paths(&read(edit, &self.group)?).into_values().collect();
        let mut scales = Vec::new();
        for parameter in scale_names(edit, &self.from)? {
            if let Some(bytes) = edit.get(SCALE_KIND, &scale_key(&self.from, &parameter))? {
                scales.push((parameter, bytes));
            }
        }

        let mut targets = vec![self.group.as_str()];
        for target in &self.to {
            check_tree_key(target)?;
            if *target != self.from && !targets.contains(&target.as_str()) {
                targets.push(target);
            }
        }
        for target in targets {
            let mut populations = read(edit, target)?;
            let paths = name_paths(&populations);
            // Group gates the member no longer has, and all that hangs on them.
            let mut gone: BTreeSet<PopulationId> = paths
                .iter()
                .filter(|(_, path)| group_paths.contains(*path) && !wanted.contains(path))
                .map(|(id, _)| *id)
                .collect();
            loop {
                let before = gone.len();
                for (id, population) in &populations {
                    if population.depends_on().any(|needed| gone.contains(&needed)) {
                        gone.insert(*id);
                    }
                }
                if gone.len() == before {
                    break;
                }
            }
            for id in &gone {
                edit.delete(POPULATION_KIND, &population_key(target, *id))?;
                populations.remove(id);
            }
            let at: BTreeMap<&NamePath, PopulationId> = paths
                .iter()
                .filter(|(id, _)| !gone.contains(id))
                .map(|(id, path)| (path, *id))
                .collect();

            let mut copies = BTreeMap::new();
            for id in &order {
                let original = &source[id];
                let copy = match source_paths.get(id).and_then(|path| at.get(path)) {
                    Some(existing) => *existing,
                    None => PopulationId(edit.new_id()),
                };
                let copied = |other: PopulationId| copies.get(&other).copied();
                let missing = || refuse(format!("population {} names one that was not synchronized", id.0));
                let population = StoredPopulation {
                    name: original.name.clone(),
                    parent: match original.parent {
                        Some(parent) => Some(copied(parent).ok_or_else(missing)?),
                        None => None,
                    },
                    rule: original.rule.with_operands(copied).ok_or_else(missing)?,
                };
                if populations.get(&copy) != Some(&population) {
                    edit.put(
                        POPULATION_KIND,
                        &population_key(target, copy),
                        &population.to_bytes(),
                    )?;
                    made.push(CopiedPopulation {
                        source: *id,
                        tree: target.to_owned(),
                        id: copy,
                    });
                }
                copies.insert(*id, copy);
            }
            for (parameter, bytes) in &scales {
                let key = scale_key(target, parameter);
                if edit.get(SCALE_KIND, &key)?.as_deref() != Some(bytes.as_slice()) {
                    edit.put(SCALE_KIND, &key, bytes)?;
                }
            }
        }
        Ok(made)
    }
}

impl Command for SyncTree {
    fn kind(&self) -> &str {
        "tree.sync"
    }

    fn label(&self) -> String {
        "Synchronize gates".to_owned()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        self.sync(edit).map(|_| ())
    }
}
