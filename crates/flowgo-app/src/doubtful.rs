//! The automatic gates worth a look, and how much each of them changes the
//! results of its sample.
//!
//! A gate is marked when it is placed ([`crate::auto_record`]). On a plate
//! where most wells have a mark, the ones to open first are those whose gate
//! decides the numbers. So the medians of the stains are taken twice: with
//! the gates as they are, and with the marked gate left out while the
//! others stay. What counts is how far the median of the stain that moves
//! most goes along that stain's axis, where a step near zero, inside the
//! noise, is small and a step between bright values is as long as their
//! ratio. The measure is FlowGo's own.
//!
//! It is the most the gate can matter, not how wrong it is: leaving a good
//! gate out can move a median far too.

use std::collections::BTreeSet;

use flowgo_comp::autofluor::{AF_INDEX_OUTPUT, AF_OUTPUT};
use flowgo_comp::{Output, is_autofluorescence};
use flowgo_gate::{GatingTree, ParameterId, Population, PopulationId, Rule, StatRequest, Statistic};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::auto::{scales_for, viability};
use crate::auto_record::brief;
use crate::error::AppError;
use crate::session::Session;

/// Medians of fewer events than this are shaky: such a gate comes after the
/// others, however far it moves them. FlowGo's own limit.
pub(crate) const FEW_EVENTS: u64 = 100;

/// The arguments of `gates.doubtful`.
#[derive(Debug, Deserialize)]
pub struct DoubtfulArgs {
    /// The samples, or nothing for all of them.
    #[serde(default)]
    pub samples: Option<Vec<u64>>,
    /// Whether to work out what each gate changes, which reads events. The
    /// marks alone come from the workspace.
    #[serde(default)]
    pub effects: bool,
}

/// An automatic gate that was marked as worth a look when it was placed and
/// is as FlowGo placed it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DoubtfulGate {
    /// The sample.
    pub sample: u64,
    /// The population of the gate.
    pub population: u64,
    /// Its name.
    pub gate: String,
    /// Why it was marked, in words.
    pub reason: String,
    /// What the gate changes. Nothing when it was not asked for, or when
    /// there is no stain or no event to tell by.
    pub effect: Option<GateEffect>,
}

/// What a gate changes: the median that moves most when the gate is left
/// out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GateEffect {
    /// The population the median is of: the last automatic gate below the
    /// marked one, or the marked one itself.
    pub inside: String,
    /// Its id.
    pub population: u64,
    /// The events in it.
    pub events: u64,
    /// The stain, by its label or else its parameter's name.
    pub stain: String,
    /// The parameter's position in the sample.
    pub parameter: usize,
    /// The median as the gates are.
    pub with: f64,
    /// The median with the marked gate left out and the others kept.
    pub without: f64,
    /// How far apart the two are, in percent of the length of the stain's
    /// axis.
    pub moves: f64,
}

impl GateEffect {
    /// The effect in words. The interface has the same (`effectText` in
    /// app/src/state/doubtful.ts).
    pub(crate) fn sentence(&self) -> String {
        format!(
            "Median of {} in {}: {} with this gate, {} without it.{}",
            self.stain,
            self.inside,
            brief(self.with),
            brief(self.without),
            match self.events {
                1 => " Only 1 event is in it.".to_owned(),
                few @ 0..FEW_EVENTS => format!(" Only {few} events are in it."),
                _ => String::new(),
            }
        )
    }
}

/// Whether a calculated parameter is the cells' own glow and not a stain.
pub(crate) fn glow(name: &str, label: Option<&str>) -> bool {
    name == AF_OUTPUT
        || name == AF_INDEX_OUTPUT
        || label.is_some_and(|label| is_autofluorescence(&Output::labelled(name, label)))
}

/// Whether a detector is one a stain is read on, by its name and label.
pub(crate) fn labelled_detector(name: &str, label: Option<&str>) -> bool {
    let name = name.to_ascii_uppercase();
    label.is_some_and(|label| !label.trim().is_empty())
        && name.ends_with("-A")
        && !name.starts_with("FS")
        && !name.starts_with("SS")
}

/// The stains a sample's results are read from: the results of its matrix,
/// or else its labelled detectors. A viability dye is no result.
pub(crate) fn stains(sample: &Sampled) -> Vec<ParameterId> {
    let label = |at: usize| sample.described(at).0;
    let unmixed = sample.file_parameters()..sample.matrix_end();
    let read: Vec<ParameterId> = if unmixed.is_empty() {
        (0..sample.file_parameters())
            .filter(|&at| labelled_detector(&sample.names[at], label(at)))
            .collect()
    } else {
        unmixed
            .filter(|&at| !glow(&sample.names[at], label(at)))
            .collect()
    };
    read.into_iter()
        .filter(|&at| !viability(&sample.names[at]) && !label(at).is_some_and(viability))
        .collect()
}

/// The part of `tree` that `wanted` stands on, without the gate `left_out`:
/// what was inside it is gated from its parent. Populations made by naming
/// that gate have no meaning then and are gone.
fn without(tree: &GatingTree, wanted: &[PopulationId], left_out: PopulationId) -> GatingTree {
    let above = tree.get(left_out).and_then(|gate| gate.parent);
    let mut needed: BTreeSet<PopulationId> = wanted.iter().copied().collect();
    for population in tree.populations().iter().rev() {
        if needed.contains(&population.id) {
            needed.extend(population.parent);
            match &population.rule {
                Rule::Gate(_) => {}
                Rule::Not(other) => {
                    needed.insert(*other);
                }
                Rule::And(others) | Rule::Or(others) => needed.extend(others),
            }
        }
    }
    let mut rest = GatingTree::new();
    for population in tree.populations() {
        if population.id == left_out || !needed.contains(&population.id) {
            continue;
        }
        let parent = if population.parent == Some(left_out) {
            above
        } else {
            population.parent
        };
        // Refused when it names a population that is not there.
        let _ = rest.insert(Population {
            parent,
            ..population.clone()
        });
    }
    rest
}

/// The order to look in: the gate that moves a median furthest first. Then
/// those with too few events for a median that holds, then those with
/// nothing to tell by.
pub(crate) fn order(a: Option<&GateEffect>, b: Option<&GateEffect>) -> std::cmp::Ordering {
    let rank = |effect: Option<&GateEffect>| match effect {
        Some(effect) if effect.events >= FEW_EVENTS => (0, -effect.moves),
        Some(effect) => (1, -effect.moves),
        None => (2, 0.0),
    };
    let (a, b) = (rank(a), rank(b));
    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
}

impl Session {
    /// The marked automatic gates that are as FlowGo placed them. With
    /// `effects`, the ones that change the results most come first.
    pub fn doubtful_gates(&self, arguments: &DoubtfulArgs) -> Result<Vec<DoubtfulGate>, AppError> {
        let samples = match &arguments.samples {
            Some(samples) => samples.clone(),
            None => {
                let guard = self.lock();
                let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
                open.samples.keys().copied().collect()
            }
        };
        let mut found = Vec::new();
        for id in samples {
            let marks: Vec<_> = self
                .auto_marks(id)?
                .into_iter()
                .filter(|mark| !mark.changed)
                .collect();
            if marks.is_empty() {
                continue;
            }
            let gates: Vec<PopulationId> = marks.iter().map(|mark| PopulationId(mark.population)).collect();
            let effects = if arguments.effects {
                // A sample whose file is gone keeps its marks.
                self.gate_effects(id, &gates)
                    .unwrap_or_else(|_| vec![None; gates.len()])
            } else {
                vec![None; gates.len()]
            };
            found.extend(marks.into_iter().zip(effects).map(|(mark, effect)| DoubtfulGate {
                sample: id,
                population: mark.population,
                gate: mark.gate,
                reason: mark.reason,
                effect,
            }));
        }
        found.sort_by(|a, b| order(a.effect.as_ref(), b.effect.as_ref()));
        Ok(found)
    }

    /// What each of these gates of a sample changes.
    pub(crate) fn gate_effects(
        &self,
        id: u64,
        gates: &[PopulationId],
    ) -> Result<Vec<Option<GateEffect>>, AppError> {
        let sample = self.sampled(id)?;
        let stains = stains(&sample);
        if stains.is_empty() {
            return Ok(vec![None; gates.len()]);
        }
        let tree = &sample.resolved.tree;
        let automatic = self.automatic(&sample)?;
        let scales = scales_for(self, &sample, &stains)?;
        let (held, mut source) = self.evaluate(&sample, &stains)?;
        let mut effects = Vec::with_capacity(gates.len());
        for &gate in gates {
            // How many cells are positive changes no median above it.
            let Some(marked) = tree.get(gate).filter(|_| automatic.contains(&gate)) else {
                effects.push(None);
                continue;
            };
            // A gate moves its own parameters by what it is.
            let own: Vec<ParameterId> = match &marked.rule {
                Rule::Gate(gate) => {
                    let (x, y) = gate.parameters();
                    std::iter::once(x).chain(y).collect()
                }
                _ => Vec::new(),
            };
            let ends = ends(tree, &automatic, gate);
            let rest = without(tree, &ends, gate);
            let evaluated = rest.evaluate(&scales, &mut source)?;
            let looked: Vec<(PopulationId, ParameterId)> = ends
                .iter()
                .flat_map(|end| stains.iter().map(move |stain| (*end, *stain)))
                .filter(|(_, stain)| !own.contains(stain))
                .collect();
            let requests: Vec<StatRequest> = looked
                .iter()
                .map(|(end, stain)| StatRequest::of(*end, Statistic::Median(*stain)))
                .collect();
            let left: Vec<StatRequest> = looked
                .iter()
                .map(|(end, stain)| StatRequest {
                    // Without the last gate the results are those of its parent.
                    population: if *end == gate { marked.parent } else { Some(*end) },
                    statistic: Statistic::Median(*stain),
                })
                .collect();
            let with = held.statistics(tree, &scales, &mut source, &requests)?;
            let without = evaluated.statistics(&rest, &scales, &mut source, &left)?;
            let mut most: Option<GateEffect> = None;
            for ((end, stain), values) in looked.into_iter().zip(with.into_iter().zip(without)) {
                let (Some(with), Some(without)) = values else {
                    continue;
                };
                let Some(scale) = scales.get(stain) else { continue };
                let at = |value: f64| scale.position(value).clamp(0.0, 1.0);
                let moves = 100.0 * (at(with) - at(without)).abs();
                if !moves.is_finite() || most.as_ref().is_some_and(|most| most.moves >= moves) {
                    continue;
                }
                most = Some(GateEffect {
                    inside: tree.get(end).map(|p| p.name.clone()).unwrap_or_default(),
                    population: end.0,
                    events: held.count(end).unwrap_or(0),
                    stain: sample
                        .described(stain)
                        .0
                        .unwrap_or(&sample.names[stain])
                        .to_owned(),
                    parameter: stain,
                    with,
                    without,
                    moves,
                });
            }
            effects.push(most);
        }
        Ok(effects)
    }
}

/// The last automatic gates of the series that starts with `gate`: the
/// populations results are read from. `gate` itself when none is below it.
fn ends(tree: &GatingTree, automatic: &BTreeSet<PopulationId>, gate: PopulationId) -> Vec<PopulationId> {
    let mut inside = BTreeSet::from([gate]);
    let mut continued = BTreeSet::new();
    for population in tree.populations() {
        if let Some(parent) = population.parent
            && inside.contains(&parent)
            && automatic.contains(&population.id)
        {
            inside.insert(population.id);
            continued.insert(parent);
        }
    }
    inside.difference(&continued).copied().collect()
}
