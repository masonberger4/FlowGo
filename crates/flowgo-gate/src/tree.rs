//! The gating tree of one sample, and its evaluation.

use crate::error::GateError;
use crate::gate::{Gate, ParameterId, PreparedGate, Scales};
use crate::mask::{EventMask, full_word};
use crate::scale::{Binner, Scale};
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
    /// changes, as well as when a gate does, or call
    /// [`update`](Self::update), which works out what changed by itself.
    pub fn evaluate<S: EventSource + ?Sized>(
        &self,
        scales: &Scales,
        source: &mut S,
    ) -> Result<Evaluation, GateError> {
        let mut evaluation = Evaluation::empty();
        self.update(scales, source, &mut evaluation)?;
        Ok(evaluation)
    }

    /// Brings an evaluation of the same sample up to date after an edit,
    /// computing again only what the edit can have changed.
    ///
    /// A population keeps its members when nothing they were computed from
    /// is different: its rule, its parent, the scales of its gate's axes,
    /// and the members of its parent and of the populations a boolean rule
    /// names. So moving one gate computes that population and everything
    /// below it again and leaves the rest of the tree alone, and renaming a
    /// population computes nothing. Only the parameters of the gates that
    /// are computed again are read, and a block of events in which a gate's
    /// parent has no member is not read at all.
    ///
    /// The result is the same, bit for bit, as [`evaluate`](Self::evaluate)
    /// gives for the tree as it is now: both run the same code.
    ///
    /// `evaluation` must come from this sample. An [`EventSource`] that
    /// gives its parameters a [`fingerprint`](EventSource::fingerprint) is
    /// checked: a parameter whose values are no longer the same, such as a
    /// compensated parameter after its matrix was edited, counts as a
    /// change to every gate on it. When the call fails the evaluation is
    /// left as it was.
    pub fn update<S: EventSource + ?Sized>(
        &self,
        scales: &Scales,
        source: &mut S,
        evaluation: &mut Evaluation,
    ) -> Result<Update, GateError> {
        let mut computed = self.compute(scales, source, evaluation)?;
        // Nothing can fail from here on, so the evaluation changes as a
        // whole or not at all.
        let mut before = std::mem::take(&mut evaluation.masks);
        let masks = computed.masks(|at| std::mem::replace(&mut before[at], EventMask::new(0)));
        Ok(self.finish(computed, masks, evaluation))
    }

    /// The same as [`update`](Self::update), but `previous` is left as it
    /// is and the up-to-date evaluation is returned. The members that are
    /// still right are copied, not computed.
    pub fn updated<S: EventSource + ?Sized>(
        &self,
        scales: &Scales,
        source: &mut S,
        previous: &Evaluation,
    ) -> Result<(Evaluation, Update), GateError> {
        let mut computed = self.compute(scales, source, previous)?;
        let masks = computed.masks(|at| previous.masks[at].clone());
        let mut evaluation = Evaluation {
            counts: previous.counts.clone(),
            ..Evaluation::empty()
        };
        let update = self.finish(computed, masks, &mut evaluation);
        Ok((evaluation, update))
    }

    /// Puts the masks of an update in place.
    fn finish(&self, computed: Computed, masks: Vec<EventMask>, evaluation: &mut Evaluation) -> Update {
        let Computed {
            events,
            inputs,
            kept,
            mut counts,
            blocks_read,
            ..
        } = computed;
        let mut update = Update {
            blocks_read,
            ..Update::default()
        };
        for (at, population) in self.populations.iter().enumerate() {
            match kept[at] {
                Some(before) => {
                    counts[at] = evaluation.counts[before];
                    update.kept += 1;
                }
                None => update.recomputed.push(population.id),
            }
        }
        *evaluation = Evaluation {
            events,
            ids: self.populations.iter().map(|p| p.id).collect(),
            masks,
            counts,
            inputs,
        };
        update
    }

    /// Computes the members of every population that `old` does not already
    /// hold as they should be.
    fn compute<S: EventSource + ?Sized>(
        &self,
        scales: &Scales,
        source: &mut S,
        old: &Evaluation,
    ) -> Result<Computed, GateError> {
        let total = source.event_count();
        let events = usize::try_from(total).map_err(|_| GateError::TooManyEvents(total))?;
        let (inputs, kept) = self.reusable(scales, source, old, events);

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
                loaded: None,
            });
            Ok(axes.len() - 1)
        };

        // A step for every population that is computed again.
        let mut steps: Vec<Option<Step>> = Vec::with_capacity(self.populations.len());
        let mut parents = Vec::with_capacity(self.populations.len());
        for (population, kept) in self.populations.iter().zip(&kept) {
            let at = |id: &PopulationId| self.position(*id).ok_or(GateError::UnknownPopulation(*id));
            parents.push(population.parent.as_ref().map(at).transpose()?);
            if kept.is_some() {
                steps.push(None);
                continue;
            }
            steps.push(Some(match &population.rule {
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
            }));
        }

        let mut fresh: Vec<Option<EventMask>> = kept
            .iter()
            .map(|kept| kept.is_none().then(|| EventMask::new(events)))
            .collect();
        let mut counts = vec![0_u64; self.populations.len()];
        let mut values = vec![
            0.0_f64;
            if axes.is_empty() {
                0
            } else {
                events.min(CHUNK_EVENTS)
            }
        ];
        let mut blocks_read = 0;

        let mut start = 0;
        let mut block = 0;
        while start < events && steps.iter().any(Option::is_some) {
            let len = (events - start).min(CHUNK_EVENTS);
            let first_word = start / 64;
            let words = len.div_ceil(64);
            for (at, step) in steps.iter().enumerate() {
                let Some(step) = step else { continue };
                let (done, rest) = fresh.split_at_mut(at);
                let word_of = |population: usize, w: usize| match kept[population] {
                    Some(before) => old.masks[before].words()[first_word + w],
                    None => done[population]
                        .as_ref()
                        .map_or(0, |mask| mask.words()[first_word + w]),
                };
                let parent_word = |w: usize| match parents[at] {
                    Some(parent) => word_of(parent, w),
                    None => full_word(first_word + w, events),
                };
                if let Step::Gate { x_axis, y_axis, .. } = step {
                    // No member of the parent in this block: nothing to
                    // test, so nothing to read.
                    if (0..words).all(|w| parent_word(w) == 0) {
                        continue;
                    }
                    for axis in [Some(*x_axis), *y_axis].into_iter().flatten() {
                        blocks_read +=
                            u64::from(load(&mut axes, axis, source, &mut values[..len], start, block)?);
                    }
                }
                let Some(out) = rest.first_mut().and_then(Option::as_mut) else {
                    continue;
                };
                let out = &mut out.words_mut()[first_word..first_word + words];
                let mut members = 0;
                for (w, out) in out.iter_mut().enumerate() {
                    let parent = parent_word(w);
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
            block += 1;
        }

        Ok(Computed {
            events,
            inputs,
            kept,
            fresh,
            counts,
            blocks_read,
        })
    }

    /// What every population is computed from, and for each one where its
    /// members are in `evaluation` when they are still right.
    fn reusable<S: EventSource + ?Sized>(
        &self,
        scales: &Scales,
        source: &S,
        evaluation: &Evaluation,
        events: usize,
    ) -> (Vec<Inputs>, Vec<Option<usize>>) {
        let inputs: Vec<Inputs> = self
            .populations
            .iter()
            .map(|p| Inputs::of(p, scales, source))
            .collect();
        let mut kept: Vec<Option<usize>> = Vec::with_capacity(self.populations.len());
        for (at, population) in self.populations.iter().enumerate() {
            let unchanged =
                |id: &PopulationId| self.position(*id).is_some_and(|p| p < at && kept[p].is_some());
            let before = evaluation
                .position(population.id)
                .filter(|_| evaluation.events == events)
                .filter(|before| evaluation.inputs[*before] == inputs[at])
                .filter(|_| population.parent.as_ref().is_none_or(unchanged))
                .filter(|_| match &population.rule {
                    Rule::Gate(_) => true,
                    Rule::Not(other) => unchanged(other),
                    Rule::And(others) | Rule::Or(others) => others.iter().all(unchanged),
                });
            kept.push(before);
        }
        (inputs, kept)
    }
}

/// Reads the block's values of an axis's parameter, unless this block
/// already has them, and bins them for every axis on that parameter. Returns
/// whether it read.
fn load<S: EventSource + ?Sized>(
    axes: &mut [Axis],
    at: usize,
    source: &mut S,
    values: &mut [f64],
    start: usize,
    block: usize,
) -> Result<bool, GateError> {
    if axes[at].loaded == Some(block) {
        return Ok(false);
    }
    let parameter = axes[at].parameter;
    source
        .read(parameter, start as u64, values)
        .map_err(GateError::Source)?;
    for axis in axes.iter_mut().filter(|a| a.parameter == parameter) {
        axis.bins.clear();
        axis.bins.extend(values.iter().map(|v| axis.binner.event_bin(*v)));
        axis.loaded = Some(block);
    }
    Ok(true)
}

/// The outcome of [`GatingTree::compute`], before it is put in an
/// evaluation.
struct Computed {
    events: usize,
    inputs: Vec<Inputs>,
    /// Per population, where its members are in the old evaluation when
    /// they were kept.
    kept: Vec<Option<usize>>,
    /// Per population, its members when they were computed.
    fresh: Vec<Option<EventMask>>,
    /// The counts of the computed populations.
    counts: Vec<u64>,
    blocks_read: u64,
}

impl Computed {
    /// The mask of every population, in tree order. `old` gives the mask at
    /// a position of the old evaluation.
    fn masks(&mut self, mut old: impl FnMut(usize) -> EventMask) -> Vec<EventMask> {
        let events = self.events;
        self.kept
            .iter()
            .zip(&mut self.fresh)
            .map(|(kept, fresh)| match kept {
                Some(before) => old(*before),
                None => fresh.take().unwrap_or_else(|| EventMask::new(events)),
            })
            .collect()
    }
}

struct Axis {
    parameter: ParameterId,
    resolution: u32,
    binner: Binner,
    /// The bin of every event of the block `loaded`.
    bins: Vec<u16>,
    /// The block the bins are of.
    loaded: Option<usize>,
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

/// Everything the members of one population are computed from, apart from
/// the members of other populations. Two populations with equal inputs,
/// gated from the same members, have the same members.
#[derive(Debug, Clone, PartialEq)]
struct Inputs {
    parent: Option<PopulationId>,
    rule: Rule,
    /// The scales of a gate's x and y axes.
    scales: [Option<Scale>; 2],
    /// What the event source says identifies the values on those axes.
    values: [u128; 2],
}

impl Inputs {
    fn of<S: EventSource + ?Sized>(population: &Population, scales: &Scales, source: &S) -> Inputs {
        let (axes, values) = match &population.rule {
            Rule::Gate(gate) => {
                let (x, y) = gate.parameters();
                (
                    [scales.get(x).cloned(), y.and_then(|y| scales.get(y).cloned())],
                    [source.fingerprint(x), y.map_or(0, |y| source.fingerprint(y))],
                )
            }
            Rule::Not(_) | Rule::And(_) | Rule::Or(_) => ([None, None], [0, 0]),
        };
        Inputs {
            parent: population.parent,
            rule: population.rule.clone(),
            scales: axes,
            values,
        }
    }
}

/// What [`GatingTree::update`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Update {
    /// The populations whose members were computed again, in tree order.
    pub recomputed: Vec<PopulationId>,
    /// How many populations kept the members they had.
    pub kept: usize,
    /// How many blocks of one parameter were read from the event source.
    pub blocks_read: u64,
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
    /// What each population's members were computed from.
    inputs: Vec<Inputs>,
}

impl Evaluation {
    /// An evaluation that holds nothing yet. [`GatingTree::update`] fills
    /// it.
    pub fn empty() -> Evaluation {
        Evaluation {
            events: 0,
            ids: Vec::new(),
            masks: Vec::new(),
            counts: Vec::new(),
            inputs: Vec::new(),
        }
    }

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

    /// True when this evaluation is what [`GatingTree::evaluate`] would
    /// return for `tree`, `scales` and `source`, given that it was made
    /// from the same sample, so that an update would compute nothing and
    /// change nothing.
    pub fn is_current<S: EventSource + ?Sized>(
        &self,
        tree: &GatingTree,
        scales: &Scales,
        source: &S,
    ) -> bool {
        let events = usize::try_from(source.event_count()).ok();
        events == Some(self.events)
            && self.ids.len() == tree.len()
            && tree
                .populations()
                .iter()
                .zip(&self.ids)
                .all(|(p, id)| p.id == *id)
            && tree
                .reusable(scales, source, self, self.events)
                .1
                .iter()
                .all(Option::is_some)
    }

    /// Populations in the evaluation.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// True when the evaluation holds no population.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Bytes of memory the membership masks take: one bit per event per
    /// population.
    pub fn mask_bytes(&self) -> u64 {
        self.masks.iter().map(|mask| mask.words().len() as u64 * 8).sum()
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

    /// A source that notes which parameters are read, and can be made to
    /// fail or to say that the values of parameter 1 are new.
    struct Spy {
        inner: Columns,
        read: Vec<ParameterId>,
        fail: bool,
        y_version: u128,
    }

    impl Spy {
        fn of(inner: Columns) -> Spy {
            Spy {
                inner,
                read: Vec::new(),
                fail: false,
                y_version: 0,
            }
        }
    }

    impl EventSource for Spy {
        fn event_count(&self) -> u64 {
            self.inner.event_count()
        }

        fn fingerprint(&self, parameter: ParameterId) -> u128 {
            if parameter == 1 { self.y_version } else { 0 }
        }

        fn read(
            &mut self,
            parameter: ParameterId,
            first: u64,
            out: &mut [f64],
        ) -> Result<(), crate::SourceError> {
            if self.fail {
                return Err("the drive is gone".into());
            }
            if !self.read.contains(&parameter) {
                self.read.push(parameter);
            }
            self.inner.read(parameter, first, out)
        }
    }

    const EVENTS: usize = 2 * CHUNK_EVENTS + 4321;

    /// Updates `evaluation` and checks that it then equals a fresh
    /// evaluation of the tree.
    fn updated(tree: &GatingTree, scales: &Scales, source: &mut Spy, evaluation: &mut Evaluation) -> Update {
        let (copy, copied) = tree.updated(scales, source, evaluation).unwrap();
        source.read.clear();
        let update = tree.update(scales, source, evaluation).unwrap();
        assert_eq!((&copy, &copied), (&*evaluation, &update));
        let read = std::mem::take(&mut source.read);
        assert_eq!(*evaluation, tree.evaluate(scales, source).unwrap());
        source.read = read;
        assert!(evaluation.is_current(tree, scales, source));
        assert_eq!(update.kept + update.recomputed.len(), tree.len());
        update
    }

    #[test]
    fn an_update_computes_only_what_an_edit_can_change() {
        let (mut scales, columns) = sample(EVENTS);
        let mut source = Spy::of(columns);
        let mut tree = tree();
        let mut evaluation = tree.evaluate(&scales, &mut source).unwrap();

        // Nothing changed: nothing is computed and nothing is read.
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(
            (update.recomputed.len(), update.kept, update.blocks_read),
            (0, 6, 0)
        );

        // A gate on x only. Its population and the three boolean ones that
        // depend on it are computed again, from x alone.
        tree.set_rule(ID(3), Rule::Gate(Gate::range(0, Interval::below(80.0))))
            .unwrap();
        assert!(!evaluation.is_current(&tree, &scales, &source));
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(update.recomputed, [ID(3), ID(5), ID(6)]);
        assert_eq!(source.read, [0]);
        assert_eq!(update.blocks_read, 3);

        // A change that reaches further through the boolean rules.
        let square = Gate::rectangle(0, 1, Interval::closed(90.0, 199.0), Interval::closed(90.0, 199.0));
        tree.set_rule(ID(2), Rule::Gate(square)).unwrap();
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(update.recomputed, [ID(2), ID(4), ID(5), ID(6)]);

        // A new name is not a new population.
        tree.set_name(ID(2), "renamed").unwrap();
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!((update.recomputed.len(), update.blocks_read), (0, 0));

        // A new population is the only one computed.
        tree.add_gate(
            ID(7),
            "deep",
            Some(ID(2)),
            Gate::range(1, Interval::at_least(120.0)),
        )
        .unwrap();
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(update.recomputed, [ID(7)]);
        assert_eq!(source.read, [1]);

        // Removing populations computes nothing.
        let removed = tree.remove(ID(3));
        assert_eq!(removed.len(), 3);
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(
            (update.recomputed.len(), update.kept, update.blocks_read),
            (0, 4, 0)
        );
        assert_eq!(evaluation.count(ID(3)), None);

        // The scale of an axis is part of every gate on it.
        scales.set(1, Scale::linear(0.0, 300.0).unwrap());
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(update.recomputed, [ID(1), ID(2), ID(4), ID(7)]);
        // The scale of a parameter no gate is on changes nothing.
        scales.set(5, Scale::linear(0.0, 300.0).unwrap());
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(update.recomputed.len(), 0);

        // New values of a parameter are a change to every gate on it, and
        // to no other: "left" is on x alone.
        tree.add_gate(ID(8), "left", None, Gate::range(0, Interval::below(100.0)))
            .unwrap();
        updated(&tree, &scales, &mut source, &mut evaluation);
        source.y_version = 1;
        assert!(!evaluation.is_current(&tree, &scales, &source));
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(update.recomputed, [ID(1), ID(2), ID(4), ID(7)]);
        assert_eq!(update.kept, 1);
    }

    #[test]
    fn a_gate_under_an_empty_parent_reads_nothing() {
        let (scales, columns) = sample(EVENTS);
        let mut source = Spy::of(columns);
        let mut tree = GatingTree::new();
        // y is 0 for 200 events out of every 40,000, which leaves the third
        // and last block of the sample without a member.
        tree.add_gate(ID(1), "first rows", None, Gate::range(1, Interval::below(1.0)))
            .unwrap();
        let mut evaluation = tree.evaluate(&scales, &mut source).unwrap();
        assert_eq!(evaluation.count(ID(1)), Some(800));
        tree.add_gate(ID(2), "child", Some(ID(1)), Gate::range(0, Interval::below(50.0)))
            .unwrap();
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(update.blocks_read, 2);
        assert_eq!(evaluation.count(ID(2)), Some(200));
    }

    #[test]
    fn a_failed_update_leaves_the_evaluation_as_it_was() {
        let (scales, columns) = sample(EVENTS);
        let mut source = Spy::of(columns);
        let mut tree = tree();
        let mut evaluation = tree.evaluate(&scales, &mut source).unwrap();
        let before = evaluation.clone();
        tree.set_rule(ID(3), Rule::Gate(Gate::range(0, Interval::below(80.0))))
            .unwrap();

        source.fail = true;
        assert!(matches!(
            tree.update(&scales, &mut source, &mut evaluation),
            Err(GateError::Source(_))
        ));
        assert_eq!(evaluation, before);
        assert!(matches!(
            tree.update(&Scales::new(), &mut source, &mut evaluation),
            Err(GateError::MissingScale(_))
        ));
        assert_eq!(evaluation, before);

        source.fail = false;
        updated(&tree, &scales, &mut source, &mut evaluation);
        assert_ne!(evaluation, before);
    }

    #[test]
    fn an_evaluation_of_another_length_is_computed_afresh() {
        let (scales, columns) = sample(1000);
        let tree = tree();
        let mut evaluation = tree.evaluate(&scales, &mut Spy::of(columns)).unwrap();
        let (_, longer) = sample(1500);
        let mut source = Spy::of(longer);
        let update = updated(&tree, &scales, &mut source, &mut evaluation);
        assert_eq!(update.recomputed.len(), 6);
        assert_eq!(evaluation.event_count(), 1500);
        assert_eq!(evaluation.mask_bytes(), 6 * 24 * 8);
    }
}
