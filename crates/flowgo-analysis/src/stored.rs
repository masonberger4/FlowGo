//! What this crate keeps in the workspace file, and how each is written.
//!
//! Four kinds of object, one small object per thing the user edits, so
//! that a step of undo records little:
//!
//! | kind | id | value |
//! |------|----|-------|
//! | [`POPULATION_KIND`] | `<tree>\|<population id>` | [`StoredPopulation::to_bytes`] |
//! | [`SCALE_KIND`] | `<tree>\|<parameter name>` | `flowgo_gate::Scale::to_bytes` |
//! | [`MATRIX_KIND`] | the matrix id, in decimal | [`matrix_to_bytes`] |
//! | [`SAMPLE_MATRIX_KIND`] | `<tree>` | [`assignment_to_bytes`] |
//!
//! A tree is the gating tree of one sample, and its key is the sample's
//! id in the workspace: any text that is not empty and has no `|` in it.
//! Population and matrix ids are numbers the workspace file has never
//! given out before (`Edit::new_id`).
//!
//! Like `flowgo-gate`'s encoding, these are exact (every number is the
//! eight bytes of its `f64`), canonical (equal definitions give equal
//! bytes, so the journal sees an edit that changed nothing), versioned,
//! and reading them never panics.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use flowgo_comp::{Output, SpilloverMatrix};
use flowgo_gate::{Gate, ParameterId, PopulationId, Rule, Shape};
use flowgo_journal::{Effect, Step};

use crate::bytes::{Reader, Why, Writer};
use crate::error::AnalysisError;

/// The kind of a stored population: one object per population.
pub const POPULATION_KIND: &str = "population";
/// The kind of a stored axis scale: one object per parameter of a tree.
pub const SCALE_KIND: &str = "scale";
/// The kind of a stored compensation or unmixing matrix.
pub const MATRIX_KIND: &str = "matrix";
/// The kind of the object that says which matrix a sample uses.
pub const SAMPLE_MATRIX_KIND: &str = "sample.matrix";

/// The version every value written here starts with.
const VERSION: u8 = 1;

/// The identity of a stored matrix. It stays the same when the matrix is
/// edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MatrixId(pub u64);

/// Checks a tree key: not empty, and no `|`, which ends the key inside a
/// population's or a scale's id.
///
/// # Errors
///
/// [`AnalysisError::Invalid`] when the key cannot be used.
pub fn check_tree_key(tree: &str) -> Result<(), AnalysisError> {
    if tree.is_empty() {
        Err(AnalysisError::Invalid(
            "a gating tree's key cannot be empty".into(),
        ))
    } else if tree.contains('|') {
        Err(AnalysisError::Invalid(format!(
            "a gating tree's key cannot contain '|': {tree:?}"
        )))
    } else {
        Ok(())
    }
}

/// The id of the object that stores a population of a tree.
pub fn population_key(tree: &str, id: PopulationId) -> String {
    format!("{tree}|{}", id.0)
}

/// The tree and the population an object id of kind [`POPULATION_KIND`]
/// names, or `None` when it is not such an id.
pub fn parse_population_key(key: &str) -> Option<(&str, PopulationId)> {
    let (tree, id) = key.split_once('|')?;
    (!tree.is_empty()).then_some((tree, PopulationId(decimal(id)?)))
}

/// The id of the object that stores the scale of a parameter of a tree.
pub fn scale_key(tree: &str, parameter: &str) -> String {
    format!("{tree}|{parameter}")
}

/// The tree and the parameter name an object id of kind [`SCALE_KIND`]
/// names, or `None` when it is not such an id. The name may contain `|`.
pub fn parse_scale_key(key: &str) -> Option<(&str, &str)> {
    key.split_once('|')
        .filter(|(tree, parameter)| !tree.is_empty() && !parameter.is_empty())
}

/// The id of the object that stores a matrix.
pub fn matrix_key(id: MatrixId) -> String {
    id.0.to_string()
}

/// The matrix an object id of kind [`MATRIX_KIND`] names, or `None` when
/// it is not such an id.
pub fn parse_matrix_key(key: &str) -> Option<MatrixId> {
    decimal(key).map(MatrixId)
}

/// A number written the one way `to_string` writes it.
fn decimal(text: &str) -> Option<u64> {
    text.parse::<u64>().ok().filter(|n| n.to_string() == text)
}

/// The populations a step created, with their trees: how the caller
/// learns the id of a population it just added.
pub fn created_populations(step: &Step) -> Vec<(String, PopulationId)> {
    step.changes
        .iter()
        .filter(|change| change.kind == POPULATION_KIND && change.effect == Effect::Created)
        .filter_map(|change| parse_population_key(&change.id))
        .map(|(tree, id)| (tree.to_owned(), id))
        .collect()
}

/// The matrices a step created: how the caller learns the id of a matrix
/// it just added.
pub fn created_matrices(step: &Step) -> Vec<MatrixId> {
    step.changes
        .iter()
        .filter(|change| change.kind == MATRIX_KIND && change.effect == Effect::Created)
        .filter_map(|change| parse_matrix_key(&change.id))
        .collect()
}

/// A population's rule with its gate on parameters by name.
///
/// The gating engine names a parameter by its position in a sample, and
/// two samples can hold the same parameters in a different order. So a
/// stored gate keeps the names of its parameters, and its positions count
/// into that short list: 0 is the x axis, 1 the y axis. A stored gate then
/// fits every sample that has parameters of those names, which is what
/// lets one gate be applied to a whole group.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedRule {
    parameters: Vec<String>,
    rule: Rule,
}

impl NamedRule {
    /// `rule`, whose gate is on positions in `names`, usually the
    /// parameter names of the sample the gate was drawn on
    /// ([`sample_parameters`](crate::sample_parameters)).
    ///
    /// # Errors
    ///
    /// When the gate is not usable, a position has no name, or a boolean
    /// rule names no population.
    pub fn new(rule: Rule, names: &[String]) -> Result<NamedRule, AnalysisError> {
        let (parameters, rule) = match rule {
            Rule::Gate(gate) => {
                gate.validate()?;
                let name = |at: ParameterId| match names.get(at) {
                    Some(name) if !name.is_empty() => Ok(name.clone()),
                    Some(_) => Err(AnalysisError::Invalid(format!("parameter {at} has no name"))),
                    None => Err(AnalysisError::Invalid(format!(
                        "the gate is on parameter {at}, and only {} are named",
                        names.len()
                    ))),
                };
                let (x, y) = gate.parameters();
                let mut parameters = vec![name(x)?];
                // A gate with the same parameter on both axes names it once.
                let y = match y.map(name).transpose()? {
                    Some(y) if y != parameters[0] => {
                        parameters.push(y);
                        1
                    }
                    _ => 0,
                };
                (parameters, Rule::Gate(on_parameters(&gate, 0, y)))
            }
            Rule::And(others) | Rule::Or(others) if others.is_empty() => {
                return Err(AnalysisError::Invalid(
                    "a boolean gate names no population".into(),
                ));
            }
            boolean => (Vec::new(), boolean),
        };
        Ok(NamedRule { parameters, rule })
    }

    /// A gate drawn on a sample whose parameters are `names`.
    ///
    /// # Errors
    ///
    /// As for [`NamedRule::new`].
    pub fn gate(gate: Gate, names: &[String]) -> Result<NamedRule, AnalysisError> {
        NamedRule::new(Rule::Gate(gate), names)
    }

    /// A NOT, AND or OR of other populations of the same tree.
    ///
    /// # Errors
    ///
    /// When the rule is a gate, which needs names, or names no population.
    pub fn boolean(rule: Rule) -> Result<NamedRule, AnalysisError> {
        NamedRule::new(rule, &[])
    }

    /// The names of the parameters the gate is on: x, then y. Empty for a
    /// boolean rule.
    pub fn parameters(&self) -> &[String] {
        &self.parameters
    }

    /// Puts a gate that is on the parameter `from` on `to`.
    pub(crate) fn rename(&mut self, from: &str, to: &str) {
        for name in self.parameters.iter_mut().filter(|name| *name == from) {
            to.clone_into(name);
        }
    }

    /// The rule. Its gate's parameters are positions in
    /// [`parameters`](Self::parameters).
    pub fn rule(&self) -> &Rule {
        &self.rule
    }

    /// The populations a boolean rule names. Empty for a gate.
    pub fn operands(&self) -> &[PopulationId] {
        match &self.rule {
            Rule::Gate(_) => &[],
            Rule::Not(other) => std::slice::from_ref(other),
            Rule::And(others) | Rule::Or(others) => others,
        }
    }

    /// The rule for a sample: every parameter name replaced by the
    /// position `position_of` gives for it.
    ///
    /// # Errors
    ///
    /// The first name `position_of` has no position for.
    pub fn on(&self, position_of: impl Fn(&str) -> Option<ParameterId>) -> Result<Rule, &str> {
        let Rule::Gate(gate) = &self.rule else {
            return Ok(self.rule.clone());
        };
        let mut positions = [0; 2];
        for (position, name) in positions.iter_mut().zip(&self.parameters) {
            *position = position_of(name).ok_or(name.as_str())?;
        }
        let (_, y) = gate.parameters();
        // `y` is 0 when both axes are the same parameter.
        Ok(Rule::Gate(on_parameters(
            gate,
            positions[0],
            positions[y.unwrap_or(0)],
        )))
    }

    /// The same rule with every population it names replaced by what
    /// `renamed` gives for it, or `None` when one has no replacement.
    pub(crate) fn with_operands(
        &self,
        renamed: impl Fn(PopulationId) -> Option<PopulationId>,
    ) -> Option<NamedRule> {
        let all = |others: &[PopulationId]| -> Option<Vec<PopulationId>> {
            others.iter().map(|other| renamed(*other)).collect()
        };
        let rule = match &self.rule {
            Rule::Gate(gate) => Rule::Gate(gate.clone()),
            Rule::Not(other) => Rule::Not(renamed(*other)?),
            Rule::And(others) => Rule::And(all(others)?),
            Rule::Or(others) => Rule::Or(all(others)?),
        };
        Some(NamedRule {
            parameters: self.parameters.clone(),
            rule,
        })
    }
}

/// `gate` moved to the parameters `x` and `y`. A range gate takes `x`.
fn on_parameters(gate: &Gate, x: ParameterId, y: ParameterId) -> Gate {
    let shape = match &gate.shape {
        Shape::Polygon { vertices, .. } => Shape::Polygon {
            x,
            y,
            vertices: vertices.clone(),
        },
        Shape::Rectangle { x_range, y_range, .. } => Shape::Rectangle {
            x,
            y,
            x_range: *x_range,
            y_range: *y_range,
        },
        Shape::Range { range, .. } => Shape::Range {
            parameter: x,
            range: *range,
        },
        Shape::Ellipse { foci, distance, .. } => Shape::Ellipse {
            x,
            y,
            foci: *foci,
            distance: *distance,
        },
    };
    Gate {
        shape,
        resolution: gate.resolution,
        inverted: gate.inverted,
    }
}

/// One population as the workspace file holds it: plain data, nothing
/// computed. Its id and its tree are in the object's id.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredPopulation {
    /// Its name, as shown in the tree.
    pub name: String,
    /// The population it is gated from, or `None` when it is gated from
    /// all the events of the sample.
    pub parent: Option<PopulationId>,
    /// What selects its events from the parent's.
    pub rule: NamedRule,
}

impl StoredPopulation {
    /// The populations this one cannot be evaluated without: its parent
    /// and the populations a boolean rule names.
    pub fn depends_on(&self) -> impl Iterator<Item = PopulationId> + '_ {
        self.parent
            .into_iter()
            .chain(self.rule.operands().iter().copied())
    }

    /// The population as bytes: a version byte, the name, the parent, the
    /// parameter names, and the rule as `flowgo_gate::Rule::to_bytes`
    /// writes it.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut writer = Writer::versioned(VERSION);
        writer.text(&self.name);
        writer.flag(self.parent.is_some());
        writer.u64(self.parent.map_or(0, |parent| parent.0));
        writer.count(self.rule.parameters.len());
        for parameter in &self.rule.parameters {
            writer.text(parameter);
        }
        writer.blob(&self.rule.rule.to_bytes());
        writer.finish()
    }

    /// Reads a population written by [`StoredPopulation::to_bytes`]. It is
    /// equal to the one written.
    ///
    /// # Errors
    ///
    /// [`AnalysisError::Invalid`] when the bytes are not a usable
    /// population.
    pub fn from_bytes(bytes: &[u8]) -> Result<StoredPopulation, AnalysisError> {
        decode_population(bytes).map_err(|why| unreadable("population", &why))
    }
}

pub(crate) fn decode_population(bytes: &[u8]) -> Result<StoredPopulation, Why> {
    let mut reader = Reader::versioned(bytes, VERSION)?;
    let name = reader.text()?;
    let has_parent = reader.flag()?;
    let parent = PopulationId(reader.u64()?);
    if !has_parent && parent.0 != 0 {
        return Err("a population without a parent names one".into());
    }
    // A name is at least the eight bytes of its length.
    let count = reader.count(8)?;
    let mut parameters = Vec::with_capacity(count);
    for _ in 0..count {
        parameters.push(reader.text()?);
    }
    let rule = Rule::from_bytes(reader.blob()?).map_err(|e| e.to_string())?;
    let rule = NamedRule::new(rule, &parameters).map_err(|e| e.to_string())?;
    // Only the one way of writing a rule is read, so that bytes and
    // definitions stay one to one.
    if rule.parameters != parameters {
        return Err("the parameter names are not the ones the gate is on".into());
    }
    reader.finish(StoredPopulation {
        name,
        parent: has_parent.then_some(parent),
        rule,
    })
}

/// A matrix as bytes: a version byte, the name, prefix and suffix, the
/// spectral flag, the kept FlowJo attributes, the outputs, the detectors,
/// every coefficient, and the detector weights when there are any.
pub fn matrix_to_bytes(matrix: &SpilloverMatrix) -> Vec<u8> {
    let mut writer = Writer::versioned(VERSION);
    writer.text(&matrix.name);
    writer.text(&matrix.prefix);
    writer.text(&matrix.suffix);
    writer.flag(matrix.spectral);
    writer.count(matrix.attributes.len());
    for (name, value) in &matrix.attributes {
        writer.text(name);
        writer.text(value);
    }
    writer.count(matrix.outputs().len());
    for output in matrix.outputs() {
        writer.text(&output.detector);
        writer.optional_text(output.label.as_deref());
        writer.optional_text(output.infix.as_deref());
    }
    writer.count(matrix.detectors().len());
    for detector in matrix.detectors() {
        writer.text(detector);
    }
    // One value per output and detector, so the count is not written again.
    for value in matrix.values() {
        writer.f64(*value);
    }
    writer.flag(matrix.weights().is_some());
    for weight in matrix.weights().unwrap_or_default() {
        writer.f64(*weight);
    }
    writer.finish()
}

/// Reads a matrix written by [`matrix_to_bytes`]. It is equal to the one
/// written, and it has passed the same checks as a matrix made with
/// `SpilloverMatrix::new`.
///
/// # Errors
///
/// [`AnalysisError::Invalid`] when the bytes are not a usable matrix.
pub fn matrix_from_bytes(bytes: &[u8]) -> Result<SpilloverMatrix, AnalysisError> {
    decode_matrix(bytes).map_err(|why| unreadable("matrix", &why))
}

pub(crate) fn decode_matrix(bytes: &[u8]) -> Result<SpilloverMatrix, Why> {
    let mut reader = Reader::versioned(bytes, VERSION)?;
    let name = reader.text()?;
    let prefix = reader.text()?;
    let suffix = reader.text()?;
    let spectral = reader.flag()?;
    let count = reader.count(16)?;
    let mut attributes = Vec::with_capacity(count);
    for _ in 0..count {
        attributes.push((reader.text()?, reader.text()?));
    }
    let count = reader.count(10)?;
    let mut outputs = Vec::with_capacity(count);
    for _ in 0..count {
        outputs.push(Output {
            detector: reader.text()?,
            label: reader.optional_text()?,
            infix: reader.optional_text()?,
        });
    }
    let count = reader.count(8)?;
    let mut detectors = Vec::with_capacity(count);
    for _ in 0..count {
        detectors.push(reader.text()?);
    }
    let floats = |reader: &mut Reader<'_>, count: usize| -> Result<Vec<f64>, Why> {
        (0..count).map(|_| reader.f64()).collect()
    };
    // Each value is read from bytes that are there, so a damaged count
    // ends the reading before it can ask for memory.
    let cells = outputs
        .len()
        .checked_mul(detectors.len())
        .ok_or_else(|| Why::from("the matrix is too large"))?;
    let values = floats(&mut reader, cells)?;
    let weights = if reader.flag()? {
        Some(floats(&mut reader, detectors.len())?)
    } else {
        None
    };
    let mut matrix = SpilloverMatrix::new(name, outputs, detectors, values).map_err(|e| e.to_string())?;
    matrix.prefix = prefix;
    matrix.suffix = suffix;
    matrix.spectral = spectral;
    matrix.attributes = attributes;
    matrix.set_weights(weights).map_err(|e| e.to_string())?;
    reader.finish(matrix)
}

/// Which matrix a sample uses, as bytes: a version byte and the id.
pub fn assignment_to_bytes(matrix: MatrixId) -> Vec<u8> {
    let mut writer = Writer::versioned(VERSION);
    writer.u64(matrix.0);
    writer.finish()
}

/// Reads what [`assignment_to_bytes`] wrote.
///
/// # Errors
///
/// [`AnalysisError::Invalid`] when the bytes are not a matrix id.
pub fn assignment_from_bytes(bytes: &[u8]) -> Result<MatrixId, AnalysisError> {
    decode_assignment(bytes).map_err(|why| unreadable("matrix assignment", &why))
}

pub(crate) fn decode_assignment(bytes: &[u8]) -> Result<MatrixId, Why> {
    let mut reader = Reader::versioned(bytes, VERSION)?;
    let matrix = MatrixId(reader.u64()?);
    reader.finish(matrix)
}

fn unreadable(what: &str, why: &str) -> AnalysisError {
    AnalysisError::Invalid(format!("stored {what} cannot be read: {why}"))
}

/// The populations of one tree, by id.
pub(crate) type Populations = BTreeMap<PopulationId, StoredPopulation>;

/// The populations in an order the gating engine takes: each one after
/// the ones it depends on, and the smallest id first among those that are
/// free to come next, so the order does not change from one call to the
/// next. The second list holds the ones that have no place: they depend
/// on a population that is not there, on themselves, or on one of those.
pub(crate) fn dependency_order(populations: &Populations) -> (Vec<PopulationId>, Vec<PopulationId>) {
    // How many of the populations it depends on are not placed yet.
    let mut waiting = BTreeMap::new();
    let mut dependents: BTreeMap<PopulationId, Vec<PopulationId>> = BTreeMap::new();
    let mut ready = BinaryHeap::new();
    for (id, population) in populations {
        let needs: BTreeSet<PopulationId> = population.depends_on().collect();
        for need in &needs {
            dependents.entry(*need).or_default().push(*id);
        }
        if needs.is_empty() {
            ready.push(Reverse(*id));
        } else {
            waiting.insert(*id, needs.len());
        }
    }
    let mut order = Vec::with_capacity(populations.len());
    while let Some(Reverse(id)) = ready.pop() {
        order.push(id);
        for dependent in dependents.get(&id).into_iter().flatten() {
            let left = waiting.get(dependent).copied().unwrap_or(0);
            if left == 1 {
                waiting.remove(dependent);
                ready.push(Reverse(*dependent));
            } else if left > 1 {
                waiting.insert(*dependent, left - 1);
            }
        }
    }
    (order, waiting.into_keys().collect())
}
