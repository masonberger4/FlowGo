//! The gating tree of one sample, and its evaluation.

use std::collections::BTreeMap;

use crate::error::GateError;
use crate::gate::{Gate, ParameterId, PreparedGate, Scales};
use crate::mask::{EventMask, full_word};
use crate::scale::Binner;
use crate::source::EventSource;

/// Events the engine reads and gates at a time. A multiple of 64, so every
/// block starts on a word of the membership masks.
pub const CHUNK_EVENTS: usize = 1 << 16;

/// The stable identity of a population. The caller chooses it, and it stays
/// the same when the population's gate, name or position changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PopulationId(pub u64);

/// What decides whether an event of the parent belongs to a population.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    /// The events of the parent that the gate selects.
    Gate(Gate),
    /// The events of the parent that are not in the named population
    /// (FlowJo's NOT gate). Not yet checked against FlowJo.
    Not(PopulationId),
    /// The events of the parent that are in every named population (FlowJo's
    /// AND gate). Not yet checked against FlowJo.
    And(Vec<PopulationId>),
    /// The events of the parent that are in at least one named population
    /// (FlowJo's OR gate). Not yet checked against FlowJo.
    Or(Vec<PopulationId>),
}

/// One population of a gating tree: plain data, nothing computed.
#[derive(Debug, Clone, PartialEq)]
pub struct Population {
    /// Its identity.
    pub id: PopulationId,
    /// Its name, as shown in the tree.
    pub name: String,
    /// The population it is gated from, or `None` when it is gated from all
    /// the events of the sample.
    pub parent: Option<PopulationId>,
    /// What selects its events from the parent's.
    pub rule: Rule,
}

/// The populations of one sample, parents before children.
///
/// The tree holds definitions only. [`evaluate`](GatingTree::evaluate) turns
/// them into an [`Evaluation`], which can be dropped and rebuilt at any
/// time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GatingTree {
    populations: Vec<Population>,
}

impl GatingTree {
    /// A tree with no populations.
    pub fn new() -> GatingTree {
        GatingTree::default()
    }

    /// Adds a population after the ones already there. Its parent, and the
    /// populations a boolean rule names, must already be in the tree, which
    /// is what keeps the tree free of cycles.
    pub fn insert(&mut self, population: Population) -> Result<(), GateError> {
        if self.position(population.id).is_some() {
            return Err(GateError::DuplicatePopulation(population.id));
        }
        self.check(population.parent, &population.rule, self.populations.len())?;
        self.populations.push(population);
        Ok(())
    }

    /// Adds a population gated by `gate`, a shorter way to call
    /// [`insert`](Self::insert).
    pub fn add_gate(
        &mut self,
        id: PopulationId,
        name: &str,
        parent: Option<PopulationId>,
        gate: Gate,
    ) -> Result<(), GateError> {
        self.insert(Population {
            id,
            name: name.to_owned(),
            parent,
            rule: Rule::Gate(gate),
        })
    }

    /// Replaces the rule of a population and returns the old one. A boolean
    /// rule may only name populations that come before this one.
    pub fn set_rule(&mut self, id: PopulationId, rule: Rule) -> Result<Rule, GateError> {
        let at = self.position(id).ok_or(GateError::UnknownPopulation(id))?;
        self.check(self.populations[at].parent, &rule, at)?;
        Ok(std::mem::replace(&mut self.populations[at].rule, rule))
    }

    /// Renames a population.
    pub fn set_name(&mut self, id: PopulationId, name: &str) -> Result<(), GateError> {
        let at = self.position(id).ok_or(GateError::UnknownPopulation(id))?;
        self.populations[at].name = name.to_owned();
        Ok(())
    }

    /// Removes a population together with everything that depends on it: its
    /// descendants, and boolean populations that name any of them. Returns
    /// what was removed, in tree order, so it can be put back.
    pub fn remove(&mut self, id: PopulationId) -> Vec<Population> {
        let mut gone = vec![false; self.populations.len()];
        let Some(first) = self.position(id) else {
            return Vec::new();
        };
        gone[first] = true;
        // Dependents always come later, so one forward pass finds them all.
        for at in first + 1..self.populations.len() {
            let population = &self.populations[at];
            let is_gone = |id: &PopulationId| self.position(*id).is_some_and(|p| gone[p]);
            let depends = population.parent.as_ref().is_some_and(is_gone)
                || match &population.rule {
                    Rule::Gate(_) => false,
                    Rule::Not(other) => is_gone(other),
                    Rule::And(others) | Rule::Or(others) => others.iter().any(is_gone),
                };
            gone[at] = depends;
        }
        let mut removed = Vec::new();
        let mut kept = Vec::new();
        for (population, gone) in self.populations.drain(..).zip(gone) {
            if gone {
                removed.push(population);
            } else {
                kept.push(population);
            }
        }
        self.populations = kept;
        removed
    }

    /// A population by its id.
    pub fn get(&self, id: PopulationId) -> Option<&Population> {
        self.position(id).map(|at| &self.populations[at])
    }

    /// Every population, parents before children.
    pub fn populations(&self) -> &[Population] {
        &self.populations
    }

    /// The populations gated directly from `parent`, or from all events when
    /// `parent` is `None`.
    pub fn children(&self, parent: Option<PopulationId>) -> impl Iterator<Item = &Population> {
        self.populations.iter().filter(move |p| p.parent == parent)
    }

    /// Populations in the tree.
    pub fn len(&self) -> usize {
        self.populations.len()
    }

    /// True when the tree has no populations.
    pub fn is_empty(&self) -> bool {
        self.populations.is_empty()
    }

    pub(crate) fn position(&self, id: PopulationId) -> Option<usize> {
        self.populations.iter().position(|p| p.id == id)
    }

    /// Checks that a rule at position `at` only reaches back in the tree.
    fn check(&self, parent: Option<PopulationId>, rule: &Rule, at: usize) -> Result<(), GateError> {
        let before = |id: PopulationId| match self.position(id) {
            Some(position) if position < at => Ok(()),
            _ => Err(GateError::UnknownPopulation(id)),
        };
        if let Some(parent) = parent {
            before(parent)?;
        }
        match rule {
            Rule::Gate(gate) => gate.validate(),
            Rule::Not(other) => before(*other),
            Rule::And(others) | Rule::Or(others) => {
                if others.is_empty() {
                    return Err(GateError::InvalidGate(
                        "a boolean gate names no population".into(),
                    ));
                }
                others.iter().try_for_each(|other| before(*other))
            }
        }
    }

    /// Finds the members of every population.
    ///
    /// The sample is read once, in blocks of [`CHUNK_EVENTS`] events, and
    /// only the parameters the gates use are read. Memory in use is one
    /// block per axis plus one bit per event per population.
    ///
    /// Counts depend on `scales`: evaluate again when a parameter's scale
    /// changes, as well as when a gate does.
    pub fn evaluate<S: EventSource + ?Sized>(
        &self,
        scales: &Scales,
        source: &mut S,
    ) -> Result<Evaluation, GateError> {
        let total = source.event_count();
        let events = usize::try_from(total).map_err(|_| GateError::TooManyEvents(total))?;

        // Every gate axis is a parameter at a resolution. Gates that share
        // one share its bins.
        let mut axes: Vec<Axis> = Vec::new();
        let mut axis_of = |parameter: ParameterId, resolution: u32| -> Result<usize, GateError> {
            if let Some(at) = axes
                .iter()
                .position(|a| a.parameter == parameter && a.resolution == resolution)
            {
                return Ok(at);
            }
            axes.push(Axis {
                parameter,
                resolution,
                binner: scales.binner(parameter, resolution)?,
                bins: Vec::new(),
            });
            Ok(axes.len() - 1)
        };

        let mut steps = Vec::with_capacity(self.populations.len());
        let mut parents = Vec::with_capacity(self.populations.len());
        for population in &self.populations {
            let at = |id: &PopulationId| self.position(*id).ok_or(GateError::UnknownPopulation(*id));
            parents.push(population.parent.as_ref().map(at).transpose()?);
            steps.push(match &population.rule {
                Rule::Gate(gate) => {
                    let gate = gate.prepare(scales)?;
                    let (x, y) = gate.axes();
                    let x_axis = axis_of(x, gate.resolution())?;
                    let y_axis = y.map(|y| axis_of(y, gate.resolution())).transpose()?;
                    Step::Gate { gate, x_axis, y_axis }
                }
                Rule::Not(other) => Step::Not(at(other)?),
                Rule::And(others) => Step::And(others.iter().map(at).collect::<Result<_, _>>()?),
                Rule::Or(others) => Step::Or(others.iter().map(at).collect::<Result<_, _>>()?),
            });
        }

        // Read each parameter once per block, however many axes use it.
        let mut by_parameter: BTreeMap<ParameterId, Vec<usize>> = BTreeMap::new();
        for (at, axis) in axes.iter().enumerate() {
            by_parameter.entry(axis.parameter).or_default().push(at);
        }

        let mut masks: Vec<EventMask> = self.populations.iter().map(|_| EventMask::new(events)).collect();
        let mut counts = vec![0_u64; self.populations.len()];
        let mut values = vec![0.0_f64; events.min(CHUNK_EVENTS)];

        let mut start = 0;
        while start < events {
            let len = (events - start).min(CHUNK_EVENTS);
            let values = &mut values[..len];
            for (parameter, users) in &by_parameter {
                source
                    .read(*parameter, start as u64, values)
                    .map_err(GateError::Source)?;
                for at in users {
                    let axis = &mut axes[*at];
                    axis.bins.clear();
                    axis.bins.extend(values.iter().map(|v| axis.binner.event_bin(*v)));
                }
            }

            let first_word = start / 64;
            let words = len.div_ceil(64);
            for (at, step) in steps.iter().enumerate() {
                let (done, rest) = masks.split_at_mut(at);
                let out = &mut rest[0].words_mut()[first_word..first_word + words];
                let word_of = |population: usize, w: usize| done[population].words()[first_word + w];
                let mut members = 0;
                for (w, out) in out.iter_mut().enumerate() {
                    let parent = match parents[at] {
                        Some(parent) => word_of(parent, w),
                        None => full_word(first_word + w, events),
                    };
                    let word = if parent == 0 {
                        0
                    } else {
                        match step {
                            Step::Gate { gate, x_axis, y_axis } => {
                                let bins_x = &axes[*x_axis].bins;
                                let bins_y = y_axis.map(|y| &axes[y].bins);
                                let mut left = parent;
                                let mut inside = 0;
                                while left != 0 {
                                    let bit = left.trailing_zeros();
                                    left &= left - 1;
                                    let event = w * 64 + bit as usize;
                                    let by = bins_y.map_or(0, |bins| bins[event]);
                                    if gate.contains_bins(bins_x[event], by) {
                                        inside |= 1 << bit;
                                    }
                                }
                                inside
                            }
                            Step::Not(other) => parent & !word_of(*other, w),
                            Step::And(others) => others.iter().fold(parent, |all, o| all & word_of(*o, w)),
                            Step::Or(others) => parent & others.iter().fold(0, |any, o| any | word_of(*o, w)),
                        }
                    };
                    *out = word;
                    members += u64::from(word.count_ones());
                }
                counts[at] += members;
            }
            start += len;
        }

        Ok(Evaluation {
            events,
            ids: self.populations.iter().map(|p| p.id).collect(),
            masks,
            counts,
        })
    }
}

struct Axis {
    parameter: ParameterId,
    resolution: u32,
    binner: Binner,
    /// The bin of every event of the current block.
    bins: Vec<u16>,
}

enum Step {
    Gate {
        gate: PreparedGate,
        x_axis: usize,
        y_axis: Option<usize>,
    },
    Not(usize),
    And(Vec<usize>),
    Or(Vec<usize>),
}

/// The members of every population of a tree, for one sample.
///
/// This is computed state. It is never stored in a workspace and can be
/// rebuilt from the tree, the scales and the events at any time.
#[derive(Debug, Clone, PartialEq)]
pub struct Evaluation {
    pub(crate) events: usize,
    pub(crate) ids: Vec<PopulationId>,
    pub(crate) masks: Vec<EventMask>,
    pub(crate) counts: Vec<u64>,
}

impl Evaluation {
    /// Events in the sample.
    pub fn event_count(&self) -> u64 {
        self.events as u64
    }

    /// Events in a population: the number FlowJo shows as its count.
    pub fn count(&self, id: PopulationId) -> Option<u64> {
        self.position(id).map(|at| self.counts[at])
    }

    /// Which events are in a population.
    pub fn mask(&self, id: PopulationId) -> Option<&EventMask> {
        self.position(id).map(|at| &self.masks[at])
    }

    /// Every population with its count, in tree order.
    pub fn counts(&self) -> impl Iterator<Item = (PopulationId, u64)> + '_ {
        self.ids.iter().copied().zip(self.counts.iter().copied())
    }

    fn position(&self, id: PopulationId) -> Option<usize> {
        self.ids.iter().position(|other| *other == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::Interval;
    use crate::scale::Scale;
    use crate::source::Columns;

    const ID: fn(u64) -> PopulationId = PopulationId;

    /// A sample whose two parameters walk through 0..200 at different rates,
    /// long enough to span several blocks and end mid-word.
    fn sample(events: usize) -> (Scales, Columns) {
        let x = (0..events).map(|i| (i % 200) as f64).collect();
        let y = (0..events).map(|i| ((i / 200) % 200) as f64).collect();
        let scales = Scales::new()
            .with(0, Scale::linear(0.0, 256.0).unwrap())
            .with(1, Scale::linear(0.0, 256.0).unwrap());
        (scales, Columns::new(vec![x, y]).unwrap())
    }

    fn tree() -> GatingTree {
        let mut tree = GatingTree::new();
        let square =
            |lo: f64, hi: f64| Gate::rectangle(0, 1, Interval::closed(lo, hi), Interval::closed(lo, hi));
        tree.add_gate(ID(1), "outer", None, square(50.0, 149.0)).unwrap();
        tree.add_gate(ID(2), "inner", Some(ID(1)), square(100.0, 199.0))
            .unwrap();
        tree.add_gate(ID(3), "left", Some(ID(1)), Gate::range(0, Interval::below(100.0)))
            .unwrap();
        tree.insert(Population {
            id: ID(4),
            name: "not inner".into(),
            parent: Some(ID(1)),
            rule: Rule::Not(ID(2)),
        })
        .unwrap();
        tree.insert(Population {
            id: ID(5),
            name: "inner or left".into(),
            parent: Some(ID(1)),
            rule: Rule::Or(vec![ID(2), ID(3)]),
        })
        .unwrap();
        tree.insert(Population {
            id: ID(6),
            name: "left and not inner".into(),
            parent: Some(ID(1)),
            rule: Rule::And(vec![ID(3), ID(4)]),
        })
        .unwrap();
        tree
    }

    /// The same membership worked out one event at a time.
    fn expected(events: usize) -> [u64; 6] {
        let mut counts = [0; 6];
        for i in 0..events {
            let (x, y) = (i % 200, (i / 200) % 200);
            let outer = (50..=149).contains(&x) && (50..=149).contains(&y);
            let inner = outer && x >= 100 && y >= 100;
            let left = outer && x < 100;
            let flags = [outer, inner, left, outer && !inner, inner || left, left && !inner];
            for (count, flag) in counts.iter_mut().zip(flags) {
                *count += u64::from(flag);
            }
        }
        counts
    }

    #[test]
    fn counts_match_a_per_event_check_across_blocks() {
        for events in [
            0,
            1,
            63,
            64,
            200,
            CHUNK_EVENTS - 1,
            CHUNK_EVENTS,
            2 * CHUNK_EVENTS + 4321,
        ] {
            let (scales, mut source) = sample(events);
            let evaluation = tree().evaluate(&scales, &mut source).unwrap();
            let counts: Vec<u64> = evaluation.counts().map(|(_, count)| count).collect();
            assert_eq!(counts, expected(events), "{events} events");
            assert_eq!(evaluation.event_count(), events as u64);
            for (id, count) in evaluation.counts() {
                let mask = evaluation.mask(id).unwrap();
                assert_eq!(mask.len(), events);
                assert_eq!(mask.count(), count);
            }
        }
    }

    #[test]
    fn a_child_is_a_subset_of_its_parent() {
        let (scales, mut source) = sample(100_000);
        let evaluation = tree().evaluate(&scales, &mut source).unwrap();
        let outer = evaluation.mask(ID(1)).unwrap();
        for id in 2..=6 {
            let child = evaluation.mask(ID(id)).unwrap();
            assert!(child.iter().all(|event| outer.contains(event)));
        }
        assert_eq!(evaluation.count(ID(9)), None);
    }

    #[test]
    fn the_tree_only_reaches_back() {
        let mut tree = tree();
        let gate = || Gate::range(0, Interval::unbounded());
        assert!(matches!(
            tree.add_gate(ID(1), "again", None, gate()),
            Err(GateError::DuplicatePopulation(PopulationId(1)))
        ));
        assert!(matches!(
            tree.add_gate(ID(7), "orphan", Some(ID(99)), gate()),
            Err(GateError::UnknownPopulation(PopulationId(99)))
        ));
        // A rule cannot name its own population or a later one.
        assert!(matches!(
            tree.set_rule(ID(4), Rule::Not(ID(4))),
            Err(GateError::UnknownPopulation(_))
        ));
        assert!(matches!(
            tree.set_rule(ID(4), Rule::Not(ID(5))),
            Err(GateError::UnknownPopulation(_))
        ));
        assert!(matches!(
            tree.set_rule(ID(4), Rule::And(vec![])),
            Err(GateError::InvalidGate(_))
        ));
        assert!(matches!(
            tree.set_rule(ID(42), Rule::Not(ID(1))),
            Err(GateError::UnknownPopulation(_))
        ));
        let old = tree.set_rule(ID(4), Rule::Not(ID(3))).unwrap();
        assert_eq!(old, Rule::Not(ID(2)));
        tree.set_name(ID(4), "not left").unwrap();
        assert_eq!(tree.get(ID(4)).unwrap().name, "not left");
        assert_eq!(tree.children(Some(ID(1))).count(), 5);
        assert_eq!(tree.children(None).count(), 1);
    }

    #[test]
    fn removing_takes_dependents_along_and_can_be_undone() {
        let mut tree = tree();
        let before = tree.clone();
        // "inner" is named by 4 and 5, and 6 names 4.
        let removed = tree.remove(ID(2));
        let ids: Vec<u64> = removed.iter().map(|p| p.id.0).collect();
        assert_eq!(ids, [2, 4, 5, 6]);
        assert_eq!(tree.len(), 2);
        assert!(tree.remove(ID(2)).is_empty());
        // Putting them back in order restores the tree, apart from order.
        for population in removed {
            tree.insert(population).unwrap();
        }
        let (scales, mut source) = sample(5000);
        let a = before.evaluate(&scales, &mut source).unwrap();
        let b = tree.evaluate(&scales, &mut source).unwrap();
        for (id, count) in a.counts() {
            assert_eq!(b.count(id), Some(count));
        }
        assert_eq!(tree.remove(ID(1)).len(), 6);
        assert!(tree.is_empty());
    }

    #[test]
    fn a_failing_source_is_an_error() {
        let (scales, _) = sample(10);
        let mut short = Columns::new(vec![vec![1.0; 10]]).unwrap();
        // Parameter 1 does not exist in this sample.
        assert!(matches!(
            tree().evaluate(&scales, &mut short),
            Err(GateError::Source(_))
        ));
        let mut source = sample(10).1;
        assert!(matches!(
            tree().evaluate(&Scales::new(), &mut source),
            Err(GateError::MissingScale(0))
        ));
    }
}
