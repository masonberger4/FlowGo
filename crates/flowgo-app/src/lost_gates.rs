//! The gates a change of matrix would take away.
//!
//! Gates hold their parameters by name. Another matrix, or none, may not
//! give a parameter that a sample's gates are on; those gates and all that
//! is inside them then have no events, though they stay stored. The commands
//! that give or take away a matrix look here first and, when asked to, stop
//! before anything is stored.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use flowgo_analysis::{MatrixId, TreeDef};
use flowgo_comp::{SpilloverMatrix, Unmixer};
use flowgo_gate::PopulationId;
use serde::Serialize;

use crate::error::AppError;
use crate::session::Open;
use crate::{derived, embed};

/// What a sample's matrix gives it: now, and after the change.
type Results = (Vec<String>, Vec<String>);

/// How many gates the sentence names. The list itself holds them all.
const NAMED: usize = 8;

/// A gate whose own parameter would go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LostGate {
    /// The gate with the ones it is inside of, such as "Cells/Live".
    pub gate: String,
    /// The parameters it is on that would go.
    pub parameters: Vec<String>,
    /// How many of the samples have this gate and would lose it.
    pub samples: usize,
}

/// What a change of matrix would do to the gates of its samples.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LostGates {
    /// The gates on a parameter that would go.
    pub gates: Vec<LostGate>,
    /// The populations that would go with them, since they are inside or
    /// built from one of them.
    pub inside: Vec<String>,
    /// How many samples would lose a gate.
    pub samples: usize,
    /// All of it in words.
    pub text: String,
}

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// A population's name after those of the populations it is inside of.
fn path(def: &TreeDef, id: PopulationId) -> String {
    let mut names = Vec::new();
    let mut seen = BTreeSet::new();
    let mut at = Some(id);
    while let Some(id) = at.filter(|id| seen.insert(*id)) {
        let Some(population) = def.population(id) else {
            break;
        };
        names.push(population.name.as_str());
        at = population.parent;
    }
    names.reverse();
    names.join("/")
}

fn sentence(gates: &[LostGate], inside: usize, samples: usize) -> String {
    let mut named: Vec<String> = gates
        .iter()
        .take(NAMED)
        .map(|gate| {
            format!(
                "{} (on {}, {})",
                gate.gate,
                gate.parameters.join(" and "),
                count(gate.samples, "sample", "samples")
            )
        })
        .collect();
    if gates.len() > NAMED {
        named.push(format!(
            "and {}",
            count(gates.len() - NAMED, "more gate", "more gates")
        ));
    }
    let with = match inside {
        0 => String::new(),
        inside => format!(
            " So would the {} that depend{} on {}.",
            count(inside, "population", "populations"),
            if inside == 1 { "s" } else { "" },
            if gates.len() == 1 { "it" } else { "them" },
        ),
    };
    format!(
        "This takes away parameters that gates of {} use. {} would show no events: {}.{with} The gates stay stored, and work again once the parameters are back.",
        count(samples, "sample", "samples"),
        count(gates.len(), "gate", "gates"),
        named.join(", "),
    )
}

/// The gates that `samples` can use now and could not with `matrix`, or
/// without a matrix when there is none. `None` when no gate would go.
pub(crate) fn lost(
    open: &Open,
    samples: &[u64],
    matrix: Option<&SpilloverMatrix>,
) -> Result<Option<LostGates>, AppError> {
    let derived = derived::stored(open)?;
    let embedded = embed::stored(open)?;
    let results = |matrix: Option<&SpilloverMatrix>, own: &[String]| -> Vec<String> {
        let own: Vec<&str> = own.iter().map(String::as_str).collect();
        matrix
            .and_then(|matrix| Unmixer::new(matrix, &own).ok())
            .map(|ready| ready.output_names().to_vec())
            .unwrap_or_default()
    };
    // The samples of a plate share their parameters and their matrix, so
    // each pair is worked out once.
    let mut known: HashMap<(String, Option<MatrixId>), Results> = HashMap::new();
    let mut gates: BTreeMap<String, (BTreeSet<String>, usize)> = BTreeMap::new();
    let mut inside = BTreeSet::new();
    let mut affected = 0;
    for sample in samples {
        let key = sample.to_string();
        let (Some(def), Some(record)) = (open.model.tree(&key), open.samples.get(sample)) else {
            continue;
        };
        let Some(panel) = open.panels.get(&record.panel) else {
            continue;
        };
        let current = open.model.matrix_of(&key);
        let own = || -> Vec<String> { panel.parameters.iter().map(|p| p.name.clone()).collect() };
        let (now, then) = known.entry((record.panel.clone(), current)).or_insert_with(|| {
            let own = own();
            (
                results(current.and_then(|id| open.model.matrix(id)), &own),
                results(matrix, &own),
            )
        });
        // The same order as in `Sampled::of`: a formula may use the results
        // of the matrix, and a run may use a formula.
        let names = |results: &[String]| {
            let mut names = own();
            names.extend_from_slice(results);
            derived::for_sample(&derived, &mut names);
            embed::for_sample(&embedded, *sample, &mut names);
            names
        };
        let (now, then) = (names(now), names(then));
        let gone: BTreeSet<&String> = now.iter().filter(|name| !then.contains(name)).collect();
        if gone.is_empty() {
            continue;
        }
        let before = def.resolve(&now);
        let after = def.resolve(&then);
        let mut any = false;
        for (id, population) in def.populations() {
            // A gate that has no events as it is loses nothing.
            if before.unresolved.contains_key(&id) || !after.unresolved.contains_key(&id) {
                continue;
            }
            any = true;
            let missing: Vec<&String> = population
                .rule
                .parameters()
                .iter()
                .filter(|name| gone.contains(name))
                .collect();
            if missing.is_empty() {
                inside.insert(path(def, id));
            } else {
                let entry = gates.entry(path(def, id)).or_default();
                entry.0.extend(missing.into_iter().cloned());
                entry.1 += 1;
            }
        }
        affected += usize::from(any);
    }
    if affected == 0 {
        return Ok(None);
    }
    let gates: Vec<LostGate> = gates
        .into_iter()
        .map(|(gate, (parameters, samples))| LostGate {
            gate,
            parameters: parameters.into_iter().collect(),
            samples,
        })
        .collect();
    let inside: Vec<String> = inside.into_iter().collect();
    Ok(Some(LostGates {
        text: sentence(&gates, inside.len(), affected),
        gates,
        inside,
        samples: affected,
    }))
}
