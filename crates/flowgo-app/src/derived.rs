//! Derived parameters: parameters computed by a formula from a sample's
//! others, such as `[FSC-A] / [SSC-A]`.
//!
//! A derived parameter belongs to the workspace and is added to every
//! sample that has the parameters its formula names, after the file's own
//! parameters and the results of the sample's matrix. It then behaves like
//! any other parameter: it can be plotted, gated, given a scale, used in
//! statistics and exported. Its values are computed through the event cache
//! the first time they are needed (`CacheSource::add_derived`).
//!
//! Each one is one object of kind [`DERIVED_KIND`] in the workspace file,
//! so creating, changing and removing one are steps of undo.

use std::collections::BTreeMap;

use flowgo_analysis::{BoundFormula, Formula, MatrixId};
use flowgo_comp::Unmixer;
use flowgo_journal::Step;
use serde::{Deserialize, Serialize};

use crate::analysis::gate_report;
use crate::error::AppError;
use crate::gating::GateReport;
use crate::off_scale::Corrects;
use crate::session::{Open, Session, run};

/// The kind of a stored derived parameter. The object id is a number.
pub const DERIVED_KIND: &str = "derived";

/// The longest name, in characters.
const MAX_NAME_CHARS: usize = 120;

/// The most derived parameters a workspace can hold.
pub(crate) const MAX_DERIVED: usize = 200;

/// The axis range a new derived parameter is shown on unless one is given.
pub(crate) const DEFAULT_MAX: f64 = 262_144.0;

/// A derived parameter as the workspace file stores it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DerivedRecord {
    /// The record's version: 1.
    pub v: u32,
    /// The parameter's name, as plots and gates name it.
    pub name: String,
    /// The formula, as the person wrote it.
    pub formula: String,
    /// The low end of the parameter's default linear axis.
    pub min: f64,
    /// The high end of the parameter's default linear axis.
    pub max: f64,
    /// The unmixed dye it stands for in live gates, when `gates.auto.plate`
    /// made it for cells off scale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corrects: Option<Corrects>,
}

/// One derived parameter, for the interface.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DerivedRow {
    /// The parameter's id in the workspace.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// Its formula, as written.
    pub formula: String,
    /// The low end of its default axis.
    pub min: f64,
    /// The high end of its default axis.
    pub max: f64,
    /// How many of the workspace's samples have every parameter the
    /// formula names, and so have this one.
    pub samples: usize,
}

/// Creates a derived parameter, or changes one when `id` is given.
#[derive(Debug, Clone, Deserialize)]
pub struct PutDerived {
    /// The parameter to change, or none to create one.
    #[serde(default)]
    pub id: Option<u64>,
    /// Its name.
    pub name: String,
    /// Its formula.
    pub formula: String,
    /// The low end of its default axis: 0, or what it was, when not given.
    #[serde(default)]
    pub min: Option<f64>,
    /// The high end of its default axis: 262144, or what it was, when not
    /// given.
    #[serde(default)]
    pub max: Option<f64>,
}

/// Names one derived parameter.
#[derive(Debug, Clone, Deserialize)]
pub struct DerivedArgs {
    /// The parameter's id.
    pub id: u64,
}

/// Checks a formula without saving it, against one sample when given.
#[derive(Debug, Clone, Deserialize)]
pub struct CheckFormula {
    /// The formula.
    pub formula: String,
    /// A sample that should have every parameter the formula uses.
    #[serde(default)]
    pub sample: Option<u64>,
}

/// What a formula check found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FormulaCheck {
    /// The parameter names the formula uses.
    pub parameters: Vec<String>,
    /// The formula as FlowGo reads it, with every operation in parentheses.
    pub reads_as: String,
}

/// Every derived parameter of the workspace, by id, which is the order
/// they are added to a sample in.
pub(crate) fn stored(open: &Open) -> Result<BTreeMap<u64, DerivedRecord>, AppError> {
    let mut found = BTreeMap::new();
    let mut bad = None;
    open.file.for_each(DERIVED_KIND, |id, bytes| {
        match (id.parse::<u64>(), serde_json::from_slice::<DerivedRecord>(bytes)) {
            (Ok(id), Ok(record)) => {
                found.insert(id, record);
            }
            _ => bad = Some(id.to_owned()),
        }
    })?;
    match bad {
        Some(id) => Err(AppError::new(
            "damaged",
            format!("The workspace holds a derived parameter {id} that this FlowGo cannot read."),
        )),
        None => Ok(found),
    }
}

/// A derived parameter fitted to one sample.
#[derive(Debug, Clone)]
pub(crate) struct SampleDerived {
    pub(crate) formula: BoundFormula,
    /// The formula, as the person wrote it.
    pub(crate) text: String,
    /// The formula as FlowGo reads it, with every operation in parentheses.
    pub(crate) reads_as: String,
    pub(crate) min: f64,
    pub(crate) max: f64,
}

/// The derived parameters a sample has, given its parameter names so far:
/// each one whose formula's parameters the sample has, and whose name it
/// does not have already. Their names are added to `names` in order, so a
/// formula may use a derived parameter made before it.
pub(crate) fn for_sample(
    records: &BTreeMap<u64, DerivedRecord>,
    names: &mut Vec<String>,
) -> Vec<SampleDerived> {
    let mut fitted = Vec::new();
    for record in records.values() {
        if names.contains(&record.name) {
            continue;
        }
        let Ok(parsed) = Formula::parse(&record.formula) else {
            continue;
        };
        let Ok(formula) = parsed.bind(names) else {
            continue;
        };
        names.push(record.name.clone());
        fitted.push(SampleDerived {
            formula,
            text: record.formula.clone(),
            reads_as: parsed.to_string(),
            min: record.min,
            max: record.max,
        });
    }
    fitted
}

fn no_derived(id: u64) -> AppError {
    AppError::not_found(format!("The workspace has no derived parameter {id}."))
}

fn checked_name(
    name: &str,
    records: &BTreeMap<u64, DerivedRecord>,
    except: Option<u64>,
) -> Result<String, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::invalid("A derived parameter needs a name."));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(AppError::invalid(format!(
            "A derived parameter's name can have at most {MAX_NAME_CHARS} characters."
        )));
    }
    if name.contains(['[', ']']) {
        return Err(AppError::invalid(
            "A derived parameter's name cannot contain square brackets.",
        ));
    }
    if records
        .iter()
        .any(|(id, record)| Some(*id) != except && record.name == name)
    {
        return Err(AppError::invalid(format!(
            "There is already a derived parameter named {name}."
        )));
    }
    Ok(name.to_owned())
}

fn checked_formula(text: &str) -> Result<Formula, AppError> {
    Formula::parse(text.trim()).map_err(|e| AppError::invalid(format!("The formula cannot be read: {e}.")))
}

impl Session {
    /// Every derived parameter of the workspace.
    pub fn derived(&self) -> Result<Vec<DerivedRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let records = stored(open)?;
        let mut rows: Vec<DerivedRow> = records
            .iter()
            .map(|(id, record)| DerivedRow {
                id: *id,
                name: record.name.clone(),
                formula: record.formula.clone(),
                min: record.min,
                max: record.max,
                samples: 0,
            })
            .collect();
        // Count per parameter list and matrix, not per sample: a plate
        // shares a few.
        let mut alike: BTreeMap<(&str, Option<MatrixId>), usize> = BTreeMap::new();
        for (id, sample) in &open.samples {
            let matrix = open.model.matrix_of(&id.to_string());
            *alike.entry((sample.panel.as_str(), matrix)).or_default() += 1;
        }
        for ((panel, matrix), count) in alike {
            let Some(panel) = open.panels.get(panel) else {
                continue;
            };
            let mut names: Vec<String> = panel.parameters.iter().map(|p| p.name.clone()).collect();
            if let Some(matrix) = matrix.and_then(|id| open.model.matrix(id)) {
                let own: Vec<&str> = names.iter().map(String::as_str).collect();
                if let Ok(unmixer) = Unmixer::new(matrix, &own) {
                    names.extend(unmixer.output_names().iter().cloned());
                }
            }
            let start = names.len();
            for_sample(&records, &mut names);
            for name in &names[start..] {
                if let Some(row) = rows.iter_mut().find(|row| row.name == *name) {
                    row.samples += count;
                }
            }
        }
        Ok(rows)
    }

    /// Reads a formula without saving anything, and when a sample is
    /// named, checks that the sample has every parameter it uses.
    pub fn check_formula(&self, arguments: &CheckFormula) -> Result<FormulaCheck, AppError> {
        let formula = checked_formula(&arguments.formula)?;
        if let Some(sample) = arguments.sample {
            let sampled = self.sampled(sample)?;
            formula
                .bind(&sampled.names)
                .map_err(|e| AppError::invalid(format!("{}: {e}.", sampled.record.name)))?;
        }
        Ok(FormulaCheck {
            parameters: formula.names().to_vec(),
            reads_as: formula.to_string(),
        })
    }

    /// Creates or changes a derived parameter, as one step of undo.
    pub fn put_derived(&self, arguments: PutDerived) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let records = stored(open)?;
        let old = match arguments.id {
            Some(id) => Some(records.get(&id).ok_or_else(|| no_derived(id))?),
            None if records.len() >= MAX_DERIVED => {
                return Err(AppError::invalid(format!(
                    "A workspace can hold at most {MAX_DERIVED} derived parameters."
                )));
            }
            None => None,
        };
        let name = checked_name(&arguments.name, &records, arguments.id)?;
        checked_formula(&arguments.formula)?;
        let min = arguments.min.or(old.map(|r| r.min)).unwrap_or(0.0);
        let max = arguments.max.or(old.map(|r| r.max)).unwrap_or(DEFAULT_MAX);
        if !(min.is_finite() && max.is_finite() && min < max) {
            return Err(AppError::invalid(
                "A derived parameter's axis needs a low end below its high end.",
            ));
        }
        let formula = arguments.formula.trim().to_owned();
        // With another formula it is the person's own.
        let corrects = old
            .filter(|old| old.formula == formula)
            .and_then(|old| old.corrects.clone());
        let record = DerivedRecord {
            v: 1,
            name,
            formula,
            min,
            max,
            corrects,
        };
        if old == Some(&record) {
            return gate_report(open, None);
        }
        let bytes = serde_json::to_vec(&record).map_err(|e| AppError::new("internal", e.to_string()))?;
        let (kind, label) = match (arguments.id, old) {
            (Some(_), Some(old)) if old.name != record.name => (
                "derived.update",
                format!("Rename derived parameter {} to {}", old.name, record.name),
            ),
            (Some(_), _) => (
                "derived.update",
                format!("Change derived parameter {}", record.name),
            ),
            (None, _) => (
                "derived.create",
                format!("Create derived parameter {}", record.name),
            ),
        };
        let step = run(open, |file| {
            file.edit(kind, &label, |edit| {
                let id = arguments.id.unwrap_or_else(|| edit.new_id());
                edit.put(DERIVED_KIND, &id.to_string(), &bytes)?;
                Ok(())
            })
        })?;
        derived_report(open, step)
    }

    /// Removes a derived parameter, as one step of undo. Gates on it stay,
    /// and have no count until a parameter of that name is back.
    pub fn remove_derived(&self, arguments: &DerivedArgs) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let records = stored(open)?;
        let record = records
            .get(&arguments.id)
            .ok_or_else(|| no_derived(arguments.id))?;
        let label = format!("Remove derived parameter {}", record.name);
        let id = arguments.id.to_string();
        let step = run(open, |file| {
            file.edit("derived.remove", &label, |edit| {
                edit.delete(DERIVED_KIND, &id)?;
                Ok(())
            })
        })?;
        derived_report(open, step)
    }
}

fn derived_report(open: &Open, step: Option<Step>) -> Result<GateReport, AppError> {
    gate_report(open, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &str, formula: &str) -> DerivedRecord {
        DerivedRecord {
            v: 1,
            name: name.into(),
            formula: formula.into(),
            min: 0.0,
            max: 10.0,
            corrects: None,
        }
    }

    #[test]
    fn a_sample_gets_the_derived_parameters_it_has_inputs_for() {
        let records = BTreeMap::from([
            (1, record("Ratio", "[FSC-A] / [SSC-A]")),
            (2, record("PE ratio", "[PE-A] / [FSC-A]")),
            (3, record("Twice", "2 * [Ratio]")),
            (4, record("FSC-A", "[SSC-A]")),
            (5, record("Broken", "[FSC-A] +")),
        ]);
        let mut names = vec!["FSC-A".to_owned(), "SSC-A".to_owned()];
        let fitted = for_sample(&records, &mut names);
        assert_eq!(names, ["FSC-A", "SSC-A", "Ratio", "Twice"]);
        assert_eq!(fitted.len(), 2);
        assert_eq!(fitted[0].formula.inputs(), [0, 1]);
        assert_eq!(fitted[1].formula.inputs(), [2]);
    }

    #[test]
    fn names_are_checked() {
        let records = BTreeMap::from([(1, record("Ratio", "[A]"))]);
        assert!(checked_name("  ", &records, None).is_err());
        assert!(checked_name("Ratio", &records, None).is_err());
        assert_eq!(checked_name(" Ratio ", &records, Some(1)).unwrap(), "Ratio");
        assert!(checked_name("[x]", &records, None).is_err());
        assert!(checked_name(&"x".repeat(121), &records, None).is_err());
    }
}
