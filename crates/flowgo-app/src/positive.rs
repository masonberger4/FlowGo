//! `gates.auto.positive`: percent positive against a control. Each sample
//! gets a gate on the stain that begins where nearly all cells of its
//! control end, so the share in it is the percentage of positive cells.
//!
//! What a sample's control is comes from the wells, by the same rule as in
//! a table by condition ([`crate::conditions`]): the wells that hold the
//! control's value and otherwise the same. Their cells are pooled, those of
//! the sample's own plate when it has any, and the gate begins at a
//! percentile of them, the 99th unless asked for another. The control's own
//! wells get the gate too and keep about one percent.
//!
//! Cells off the instrument's scale ([`crate::off_scale_results`]) do not
//! decide where a gate begins. They are brighter than they read, so those a
//! population keeps are in the gate, the control's own among them. The few
//! that read below it, or that another stain clipped, are told as a doubt.
//! A bright tail of a control can be left out on request in the same way.
//!
//! The gates are ordinary ones, each with the record of its rule
//! ([`crate::auto_record`]). Placing them again moves those that are still
//! as the rule left them. Where a control is a doubtful one the reason is
//! told, kept in the records, and marked on the control's own gates.

use std::collections::{BTreeMap, BTreeSet};

use flowgo_analysis::{AddChain, NamedRule, SetRule, population_key};
use flowgo_gate::{
    ControlCells, ControlCheck, ControlCut, EventMask, EventSource, Gate, GateError, Interval, PopulationId,
    Shape, control_cut, control_needs, count_from,
};
use flowgo_journal::{Command, CommandError, Edit};
use serde::{Deserialize, Serialize};

use crate::analysis::{Sampled, execute};
use crate::auto::{AutoSkipped, scales_for};
use crate::auto_record::{AUTO_GATE_KIND, AddAuto, AutoRecord, AutoRule, ControlWell, LeftOut};
use crate::conditions::{self, Compare, Conditions, Well, label, some_of};
use crate::doubtful::stains;
use crate::error::AppError;
use crate::gating::GateReport;
use crate::layout::at_name_path;
use crate::session::Session;
use crate::tables::{ColumnRecord, ColumnSpec, Problems, RunTable, TableRecord, put};

/// The percentile of the control where a gate begins.
const PERCENTILE: f64 = 99.0;
/// The values read at once.
const CHUNK: usize = 65_536;
/// The percentage of a sample's cells off scale that may be on the wrong
/// side of its gate, from which on it is said.
const UNSURE: f64 = 1.0;

/// The arguments of `gates.auto.positive`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PositiveArgs {
    /// A table by condition with a control: its stain columns say the
    /// populations and stains, and it is given a column with the percentage
    /// after each. Without it, `conditions` and `path` are needed.
    pub table: Option<u64>,
    /// The group whose samples are gated. Not with `samples`.
    pub group: Option<u64>,
    /// The samples to gate, their controls among them.
    pub samples: Option<Vec<u64>>,
    /// What the wells hold and which are the control.
    pub conditions: Option<Conditions>,
    /// The population the gates are placed in, by its path of names. Empty
    /// is all events.
    pub path: Option<Vec<String>>,
    /// The stains, by short name. Left out: all of them.
    pub parameters: Option<Vec<String>>,
    /// The percentile of the control where a gate begins, from 50 to below
    /// 100. Left out: 99.
    pub percentile: Option<f64>,
    /// Leave a control's bright tail out, so that the gate begins at the
    /// percentile of its main group. The tail then counts as positive.
    pub leave_out_tail: bool,
}

/// One control, and the gate it gave.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ControlUsed {
    /// What its wells hold.
    pub control: String,
    /// Its samples, by name.
    pub samples: Vec<String>,
    /// The population that is gated from.
    pub inside: String,
    /// The gate's population.
    pub gate: String,
    /// The control's cells that decided where the gate begins.
    pub events: u64,
    /// Its cells left out, since they are off the instrument's scale.
    pub off_scale: u64,
    /// Its cells left out, since they are in its bright tail.
    pub tail: u64,
    /// Where the gate begins.
    pub from: f64,
    /// How many samples were given the gate, its own included.
    pub used_by: usize,
    /// Why it is worth a look, in words, when it is.
    pub reason: Option<String>,
}

/// The reply of `gates.auto.positive`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PositiveReport {
    /// The step, as every edit of gates reports it.
    #[serde(flatten)]
    pub report: GateReport,
    /// The percentile of the control the gates begin at.
    pub percentile: f64,
    /// Samples that have the gates now.
    pub gated: usize,
    /// Gates placed for the first time, and gates moved to where they
    /// belong now.
    pub added: usize,
    /// See `added`.
    pub moved: usize,
    /// The new populations, by path.
    pub populations: Vec<Vec<String>>,
    /// The columns the table was given.
    pub columns: usize,
    /// Every control and its gate.
    pub controls: Vec<ControlUsed>,
    /// Samples left without a gate, and why.
    pub skipped: Vec<AutoSkipped>,
    /// What to know of the whole, in sentences.
    pub notes: Vec<String>,
}

/// A gate the rule placed, moved to where the rule puts it now.
struct MoveAuto {
    set: SetRule,
    record: AutoRecord,
}

impl Command for MoveAuto {
    fn kind(&self) -> &str {
        "gates.auto"
    }

    fn label(&self) -> String {
        self.set.label()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        self.set.apply(edit)?;
        let bytes = serde_json::to_vec(&self.record)?;
        edit.put(
            AUTO_GATE_KIND,
            &population_key(&self.set.tree, self.set.id),
            &bytes,
        )?;
        Ok(())
    }
}

/// Stores a table as part of the step.
struct PutTable {
    id: u64,
    table: TableRecord,
}

impl Command for PutTable {
    fn kind(&self) -> &str {
        "table.update"
    }

    fn label(&self) -> String {
        format!("Change table {}", self.table.name)
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        put(edit, self.id, &self.table)
    }
}

/// Why a control is worth a look, in words. A number that differs between
/// controls stands right before a percent sign (see `assistant::steps`).
fn told(check: ControlCheck) -> String {
    match check {
        ControlCheck::Few { under, above } => format!(
            "The control has fewer than {under} cells here, so fewer than {above} of them decide where the gate begins."
        ),
        ControlCheck::Tail { percent } => format!(
            "{percent:.0}% of the control's cells are far brighter than its main group, and they decide where the gate begins. The percentage can read too low, so go by the median too."
        ),
        ControlCheck::TailLeftOut { percent } => format!(
            "{percent:.0}% of the control's cells are far brighter than its main group. They were left out when the gate was placed, so they count as positive in the control too, and maybe as many in the samples."
        ),
        ControlCheck::OffScale { percent } => format!(
            "{percent:.0}% of the control's cells are off the instrument's scale. They do not decide where the gate begins and count as positive, so maybe as many in the samples are no more than background."
        ),
        ControlCheck::Top => "The control is so bright that the gate begins in the top part of the axis, where few cells can be. The percentage reads too low, so go by the median too.".to_owned(),
        _ => "The control is unlike a usual one.".to_owned(),
    }
}

/// What to say of all the controls that are doubtful for one reason.
fn together(controls: &[(ControlCheck, String)], of: usize) -> Vec<String> {
    let mut notes = Vec::new();
    let mut say = |of_kind: &dyn Fn(&ControlCheck) -> bool, what: &str| {
        let mut names: Vec<String> = Vec::new();
        for (_, name) in controls.iter().filter(|(check, _)| of_kind(check)) {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        if !names.is_empty() {
            notes.push(format!(
                "Of the {of} controls, {} {what} They are: {}.",
                names.len(),
                some_of(&names)
            ));
        }
    };
    say(
        &|check| matches!(check, ControlCheck::Tail { .. }),
        "with a bright tail that decides where the gate begins. The percentages against them can read too low, so go by the median too. Placing the gates again with the control's bright tail left out counts the cells above its main group instead.",
    );
    say(
        &|check| matches!(check, ControlCheck::TailLeftOut { .. }),
        "with a bright tail that was left out when the gates were placed. That tail counts as positive in the control, so compare the percentages with the control's own.",
    );
    say(
        &|check| matches!(check, ControlCheck::OffScale { .. }),
        "with many cells off the instrument's scale, which count as positive. Compare the percentages with the control's own.",
    );
    say(
        &|check| matches!(check, ControlCheck::Top),
        "so bright that hardly any cell can be brighter. The percentages against them read too low, so go by the median too.",
    );
    say(
        &|check| matches!(check, ControlCheck::Few { .. }),
        "with few cells, so that a handful of them decide where the gate begins.",
    );
    notes
}

/// What the gate on the positive cells of a stain is called.
pub(crate) fn positive_name(stain: &str) -> String {
    format!("{}+", stain.trim())
}

/// A path as a person reads it.
fn shown(path: &[String]) -> String {
    if path.is_empty() {
        "all events".to_owned()
    } else {
        path.join("/")
    }
}

/// What the wells of a control gave: the cut, or why there is none.
type Found = Result<ControlCut, String>;

/// How a gate is placed.
#[derive(Clone, Copy)]
struct How {
    percentile: f64,
    without_tail: bool,
}

/// The values of a stain in a population.
#[derive(Default)]
struct StainValues {
    on_scale: Vec<f64>,
    /// Of cells off scale in the stain's own light.
    own: Vec<f64>,
    /// Of cells off scale in the light of another stain.
    other: Vec<f64>,
}

impl StainValues {
    fn off_scale(&self) -> u64 {
        (self.own.len() + self.other.len()) as u64
    }

    fn count(&self) -> u64 {
        self.on_scale.len() as u64 + self.off_scale()
    }
}

impl Session {
    /// Gates each sample's positive cells against its control, as one step
    /// of undo.
    pub fn auto_positive(&self, arguments: &PositiveArgs) -> Result<PositiveReport, AppError> {
        let percentile = arguments.percentile.unwrap_or(PERCENTILE);
        if !(50.0..100.0).contains(&percentile) {
            return Err(AppError::invalid(
                "The gate begins at a percentile of the control from 50 to below 100, such as 99.",
            ));
        }
        let how = How {
            percentile,
            without_tail: arguments.leave_out_tail,
        };
        let (mut table, ids) = match arguments.table {
            Some(id) => {
                let run = RunTable {
                    id,
                    group: arguments.group,
                    samples: arguments.samples.clone(),
                    path: None,
                    summary_rows: None,
                    layout: None,
                    math: false,
                };
                let (table, ids) = self.table_and_samples(&run)?;
                (Some((id, table)), ids)
            }
            None => match (&arguments.samples, arguments.group) {
                (Some(samples), None) => (None, samples.clone()),
                (None, Some(group)) => {
                    let found = self.groups()?.into_iter().find(|row| row.id == group);
                    let members = found.map(|row| row.members);
                    (
                        None,
                        members.ok_or_else(|| {
                            AppError::not_found(format!("The workspace has no group {group}."))
                        })?,
                    )
                }
                _ => return Err(AppError::invalid("Say which samples: a list or a group.")),
            },
        };
        let asked = match (&arguments.conditions, &table) {
            (Some(asked), _) => Some(asked.clone()),
            (None, Some((_, table))) => table.conditions.clone(),
            (None, None) => None,
        };
        let conditions = conditions::checked(asked)?;
        let (conditions, compare) = match conditions {
            Some(Conditions {
                by,
                compare: Some(compare),
            }) => {
                let conditions = Conditions {
                    by,
                    compare: Some(compare.clone()),
                };
                (conditions, compare)
            }
            _ => {
                return Err(AppError::invalid(
                    "Percent positive needs a control: say which plate-map column tells it from the rest, and its value there.",
                ));
            }
        };

        let mut problems = Problems::default();
        let (wells, unnamed) = self.wells(&conditions.by, &ids, &mut problems);
        let sampled: Vec<Sampled> = wells
            .iter()
            .map(|well| self.sampled(well.sample))
            .collect::<Result<_, _>>()?;
        let targets = match &table {
            Some((_, table)) => table_targets(table, &sampled),
            None => given_targets(arguments, &sampled)?,
        };
        if targets.is_empty() {
            return Err(AppError::invalid(if table.is_some() {
                "The table has no column with the median or mean of a stain, so there is nothing to place a gate on. Add one first."
            } else {
                "These samples have no stain to place a gate on."
            }));
        }
        let controls = self.controls_of(&conditions, &compare, &wells)?;

        let mut step = Step::default();
        for (path, parameter) in &targets {
            self.gate_target((path, parameter), how, (&wells, &sampled, &controls), &mut step)?;
        }
        let mut columns = 0;
        if let Some((id, table)) = &mut table {
            columns = add_columns(table, &step.placed);
            if columns > 0 {
                step.commands.push(Box::new(PutTable {
                    id: *id,
                    table: table.clone(),
                }));
            }
        }

        let uncontrolled = controls.iter().filter(|control| control.is_none()).count();
        let mut notes = together(&step.doubts, step.controls.len());
        for (reason, names) in &step.left {
            notes.push(format!(
                "{} got no gate. {reason} They are: {}.",
                match names.len() {
                    1 => "1 sample".to_owned(),
                    count => format!("{count} samples"),
                },
                some_of(names)
            ));
        }
        notes.extend(without_column(&conditions, &compare, &wells, &controls));
        if uncontrolled > 0 {
            notes.push(format!(
                "Samples without a {}, or set to have no control, got no gate: {uncontrolled}.",
                compare.column
            ));
        }
        if unnamed > 0 {
            notes.push(format!(
                "Samples that hold no {} got no gate: {unnamed}.",
                conditions.by.join(" or ")
            ));
        }
        if step.elsewhere > 0 {
            notes.push(format!(
                "Samples whose control is on another plate, since their own has none: {}.",
                step.elsewhere
            ));
        }
        if !step.unsure.is_empty() {
            let names: Vec<String> = step.unsure.iter().cloned().collect();
            notes.push(format!(
                "In {} of the samples, {UNSURE}% of the cells or more are off the instrument's scale and may be on the wrong side of the gate: they read below it, or another stain put them off scale. They are: {}.",
                names.len(),
                some_of(&names)
            ));
        }
        notes.extend(problems.finish());

        let label = match step.gated.len() {
            1 => "Gate positive cells of 1 sample".to_owned(),
            count => format!("Gate positive cells of {count} samples"),
        };
        let report = {
            let mut guard = self.lock();
            let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
            execute(open, step.commands, label, None)?
        };
        Ok(PositiveReport {
            report,
            percentile,
            gated: step.gated.len(),
            added: step.added,
            moved: step.moved,
            populations: step.placed.into_iter().map(|placed| placed.gate).collect(),
            columns,
            controls: step.controls,
            skipped: step.skipped,
            notes,
        })
    }

    /// The control of each well: what it holds and its wells, those on the
    /// well's own plate when there are any, and whether they are.
    fn controls_of(
        &self,
        conditions: &Conditions,
        compare: &Compare,
        wells: &[Well],
    ) -> Result<Vec<Option<Control>>, AppError> {
        let plates: BTreeMap<u64, Option<String>> = self
            .samples()?
            .into_iter()
            .map(|row| (row.id, row.plate))
            .collect();
        let plate = |at: usize| plates.get(&wells[at].sample).cloned().flatten();
        let at = conditions.by.iter().position(|by| *by == compare.column);
        let within = conditions.shared_with_control();
        let of = |(row, well): (usize, &Well)| {
            let (value, found) = conditions.control_of(wells, &well.holds)?;
            let near: Vec<usize> = found
                .iter()
                .copied()
                .filter(|other| plate(*other) == plate(row))
                .collect();
            let elsewhere = near.is_empty() && !found.is_empty();
            let mut holds: Vec<Option<String>> = well
                .holds
                .iter()
                .zip(&conditions.by)
                .map(|(held, by)| held.clone().filter(|_| within.contains(by)))
                .collect();
            if let Some(at) = at {
                holds[at] = Some(value.clone());
            }
            Some(Control {
                missing: if within.is_empty() {
                    format!("There is no sample with {value}.")
                } else {
                    format!("No sample with {value} has the same {}.", within.join(" and "))
                },
                holds: label(&holds),
                wells: if elsewhere { found } else { near },
                elsewhere,
            })
        };
        Ok(wells.iter().enumerate().map(of).collect())
    }

    /// Places the gate of one stain in one population on every well.
    fn gate_target(
        &self,
        (path, parameter): (&[String], &str),
        how: How,
        (wells, sampled, controls): (&[Well], &[Sampled], &[Option<Control>]),
        step: &mut Step,
    ) -> Result<(), AppError> {
        // One name for all, or a table could not find the gates.
        let Some(stain) = sampled.iter().find_map(|sample| {
            let at = sample.position(parameter)?;
            Some(sample.described(at).0.unwrap_or(parameter).trim().to_owned())
        }) else {
            return Ok(());
        };
        let name = positive_name(&stain);
        let gate_path: Vec<String> = path.iter().cloned().chain([name.clone()]).collect();
        let mut cuts: BTreeMap<&[usize], (Found, Option<usize>)> = BTreeMap::new();
        let mut placed = false;
        for (at, sample) in sampled.iter().enumerate() {
            let Some(control) = &controls[at] else { continue };
            if control.wells.is_empty() {
                step.skip(&wells[at], control.missing.clone());
                continue;
            }
            let (position, parent) = match place(sample, path, parameter) {
                Ok(found) => found,
                Err(reason) => {
                    step.skip(&wells[at], reason);
                    continue;
                }
            };
            // A gate that is there: this rule's own is moved, any other stays.
            let there = at_name_path(sample, &gate_path).map(PopulationId);
            if let Some(there) = there
                && !self.placed_here(sample, there)?
            {
                step.skip(
                    &wells[at],
                    format!("They have a population {name} that was not placed this way or was changed since, and it was left as it is."),
                );
                continue;
            }
            if !cuts.contains_key(control.wells.as_slice()) {
                let found = self.cut_of(&control.wells, sampled, path, parameter, how);
                let told_at = found.as_ref().ok().map(|cut| {
                    step.controls.push(ControlUsed {
                        control: control.holds.clone(),
                        samples: control.wells.iter().map(|at| wells[*at].name.clone()).collect(),
                        inside: shown(path),
                        gate: name.clone(),
                        events: cut.at.events,
                        off_scale: cut.off_scale,
                        tail: cut.tail,
                        from: cut.at.value,
                        used_by: 0,
                        reason: reason(cut),
                    });
                    let doubts = cut.checks.iter().map(|check| (*check, control.holds.clone()));
                    step.doubts.extend(doubts);
                    step.controls.len() - 1
                });
                cuts.insert(control.wells.as_slice(), (found, told_at));
            }
            let cut = match &cuts[control.wells.as_slice()] {
                (Ok(cut), told_at) => {
                    if let Some(used) = told_at.and_then(|at| step.controls.get_mut(at)) {
                        used.used_by += 1;
                    }
                    cut
                }
                (Err(why), _) => {
                    step.skip(&wells[at], why.clone());
                    continue;
                }
            };
            let values = match self.stain_values(sample, parent, position) {
                Ok(values) => values,
                Err(error) => {
                    step.skip(&wells[at], error.message);
                    continue;
                }
            };
            let scales = scales_for(self, sample, &[position])?;
            let inside = match scales.get(position) {
                Some(scale) => {
                    let above = |values: &[f64]| count_from(scale, values, cut.at.value);
                    let own = above(&values.own)?;
                    let unsure = values.off_scale() - own;
                    if unsure as f64 >= UNSURE / 100.0 * values.count().max(1) as f64 {
                        step.unsure.insert(wells[at].name.clone());
                    }
                    above(&values.on_scale)? + own + above(&values.other)?
                }
                None => 0,
            };
            let rule = AutoRule::Positive {
                stain: stain.clone(),
                inside: shown(path),
                control: control.holds.clone(),
                percentile: how.percentile,
                median: cut.median,
                events: cut.at.events + cut.off_scale + cut.tail,
                left_out: LeftOut {
                    off_scale: cut.off_scale,
                    tail: cut.tail,
                },
                wells: control
                    .wells
                    .iter()
                    .map(|at| ControlWell {
                        sample: sampled[*at].id,
                        name: wells[*at].name.clone(),
                        population: place(&sampled[*at], path, parameter)
                            .ok()
                            .and_then(|(_, population)| population)
                            .map(|population| population.0),
                    })
                    .collect(),
                caution: reason(cut),
            };
            let gate = Gate::new(Shape::Range {
                parameter: position,
                range: Interval::at_least(cut.at.value),
            });
            let record = AutoRecord::positive(
                rule,
                parameter,
                cut.at.value,
                (values.count(), inside),
                control.wells.contains(&at),
            );
            self.store_scales(sample, &[position], &mut step.commands)?;
            let rule = NamedRule::gate(gate, &sample.names)?;
            if let Some(id) = there {
                step.moved += 1;
                step.commands.push(Box::new(MoveAuto {
                    set: SetRule {
                        tree: sample.key.clone(),
                        id,
                        rule,
                        nudge: false,
                    },
                    record,
                }));
            } else {
                step.added += 1;
                step.commands.push(Box::new(AddAuto {
                    chain: AddChain {
                        tree: sample.key.clone(),
                        parent,
                        populations: vec![(name.clone(), rule)],
                    },
                    records: vec![Some(record)],
                }));
            }
            step.gated.insert(sample.id);
            step.elsewhere += usize::from(control.elsewhere);
            placed = true;
        }
        if placed {
            step.placed.push(Placed {
                path: path.to_vec(),
                parameter: parameter.to_owned(),
                gate: gate_path,
            });
        }
        Ok(())
    }

    /// The cut the pooled cells of these wells give, or why there is none.
    fn cut_of(
        &self,
        control: &[usize],
        sampled: &[Sampled],
        path: &[String],
        parameter: &str,
        How {
            percentile,
            without_tail,
        }: How,
    ) -> Found {
        let mut cells = ControlCells::default();
        for at in control {
            let sample = &sampled[*at];
            // A control well that cannot be read is no reason to leave out
            // the others.
            let Ok((position, population)) = place(sample, path, parameter) else {
                continue;
            };
            let Ok(more) = self.stain_values(sample, population, position) else {
                continue;
            };
            cells.off_scale += more.off_scale();
            cells.values.extend(more.on_scale);
            let range = sample.described(position).1;
            if range.is_finite() {
                cells.top = Some(cells.top.map_or(range, |top| top.max(range)));
            }
        }
        control_cut(&mut cells, percentile, without_tail).ok_or_else(|| {
            format!(
                "The control has fewer than {} cells {}in {}, too few to say where its {percentile}th percentile is.",
                control_needs(percentile),
                if cells.off_scale > 0 { "on the instrument's scale " } else { "" },
                shown(path)
            )
        })
    }

    /// The values of a parameter for the events of a population, those off
    /// the instrument's scale apart.
    fn stain_values(
        &self,
        sample: &Sampled,
        population: Option<PopulationId>,
        parameter: usize,
    ) -> Result<StainValues, AppError> {
        let off = self.events_off_scale(sample, parameter)?;
        let (held, mut source) = match population {
            Some(_) => {
                let (held, source) = self.evaluate(sample, &[parameter])?;
                (Some(held), source)
            }
            None => (None, self.source(sample, &[parameter])?),
        };
        let mask: Option<&EventMask> = match (population, &held) {
            (Some(id), Some(held)) => Some(held.mask(id).ok_or_else(|| sample.not_shown(id.0))?),
            _ => None,
        };
        let events = source.event_count() as usize;
        let mut values = StainValues::default();
        let mut chunk = vec![0.0; CHUNK.min(events)];
        for first in (0..events).step_by(CHUNK) {
            let part = &mut chunk[..CHUNK.min(events - first)];
            source
                .read(parameter, first as u64, part)
                .map_err(GateError::Source)?;
            for (event, value) in part.iter().enumerate().map(|(at, value)| (first + at, *value)) {
                if value.is_nan() || mask.is_some_and(|mask| !mask.contains(event)) {
                    continue;
                }
                match &off {
                    Some(off) if off.own.contains(event) => &mut values.own,
                    Some(off) if off.other.contains(event) => &mut values.other,
                    _ => &mut values.on_scale,
                }
                .push(value);
            }
        }
        Ok(values)
    }

    /// Whether a population is one this rule placed and nobody changed.
    fn placed_here(&self, sample: &Sampled, id: PopulationId) -> Result<bool, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let Some(bytes) = open.file.get(AUTO_GATE_KIND, &population_key(&sample.key, id))? else {
            return Ok(false);
        };
        let stored = sample.def.as_ref().and_then(|def| def.population(id));
        Ok(match (serde_json::from_slice::<AutoRecord>(&bytes), stored) {
            (Ok(record), Some(stored)) => record.is_positive() && record.still(stored),
            _ => false,
        })
    }
}

/// Which column a control must share keeps the most samples from having one,
/// and how many would have one without it.
fn without_column(
    conditions: &Conditions,
    compare: &Compare,
    wells: &[Well],
    controls: &[Option<Control>],
) -> Option<String> {
    let alone: Vec<&Well> = wells
        .iter()
        .zip(controls)
        .filter(|(_, control)| control.as_ref().is_some_and(|control| control.wells.is_empty()))
        .map(|(well, _)| well)
        .collect();
    let within = conditions.shared_with_control();
    let mut best: Option<(usize, &String)> = None;
    for left_out in &within {
        let looser = Conditions {
            by: conditions.by.clone(),
            compare: Some(Compare {
                within: Some(within.iter().filter(|name| *name != left_out).cloned().collect()),
                ..compare.clone()
            }),
        };
        let solved = alone
            .iter()
            .filter(|well| {
                looser
                    .control_of(wells, &well.holds)
                    .is_some_and(|(_, found)| !found.is_empty())
            })
            .count();
        if solved > best.map_or(0, |(most, _)| most) {
            best = Some((solved, left_out));
        }
    }
    best.map(|(solved, name)| {
        format!(
            "If a control need not have the same {name}, {solved} of the {} samples without one would have one.",
            alone.len()
        )
    })
}

/// The control of one well.
struct Control {
    /// What its wells hold, as far as it matters.
    holds: String,
    /// Its wells, by position.
    wells: Vec<usize>,
    /// Whether they are on another plate.
    elsewhere: bool,
    /// What to say when it has no wells.
    missing: String,
}

/// A gate that was placed: the population it is in, its stain and itself.
struct Placed {
    path: Vec<String>,
    parameter: String,
    gate: Vec<String>,
}

/// What the step is made of so far.
#[derive(Default)]
struct Step {
    commands: Vec<Box<dyn Command + Send>>,
    placed: Vec<Placed>,
    gated: BTreeSet<u64>,
    added: usize,
    moved: usize,
    elsewhere: usize,
    controls: Vec<ControlUsed>,
    /// The samples where cells off scale may be on the wrong side.
    unsure: BTreeSet<String>,
    /// The doubtful controls: why, and what they hold.
    doubts: Vec<(ControlCheck, String)>,
    skipped: Vec<AutoSkipped>,
    /// The names of the skipped samples by reason.
    left: BTreeMap<String, Vec<String>>,
}

impl Step {
    fn skip(&mut self, well: &Well, reason: String) {
        let names = self.left.entry(reason.clone()).or_default();
        if names.contains(&well.name) {
            return;
        }
        names.push(well.name.clone());
        self.skipped.push(AutoSkipped {
            sample: well.sample,
            name: well.name.clone(),
            reason,
        });
    }
}

fn reason(cut: &ControlCut) -> Option<String> {
    let said: Vec<String> = cut.checks.iter().map(|check| told(*check)).collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// Where a sample has the parameter and the population, or why it has not.
fn place(
    sample: &Sampled,
    path: &[String],
    parameter: &str,
) -> Result<(usize, Option<PopulationId>), String> {
    let position = sample
        .position(parameter)
        .ok_or_else(|| format!("They have no parameter {parameter}."))?;
    if path.is_empty() {
        return Ok((position, None));
    }
    match at_name_path(sample, path) {
        Some(id) => Ok((position, Some(PopulationId(id)))),
        None => Err(format!("They have no population {}.", shown(path))),
    }
}

/// The populations and stains a table shows a median or a mean of.
fn table_targets(table: &TableRecord, sampled: &[Sampled]) -> Vec<(Vec<String>, String)> {
    let known: BTreeSet<&str> = sampled
        .iter()
        .flat_map(|sample| stains(sample).into_iter().map(|at| sample.names[at].as_str()))
        .collect();
    let mut targets = Vec::new();
    for column in &table.columns {
        if let ColumnSpec::Statistic {
            path,
            stat,
            parameter: Some(parameter),
            ..
        } = &column.value
            && matches!(stat.as_str(), "median" | "geometric_mean" | "mean")
            && known.contains(parameter.as_str())
        {
            let target = (path.clone(), parameter.clone());
            if !targets.contains(&target) {
                targets.push(target);
            }
        }
    }
    targets
}

/// The population and the stains the arguments name.
fn given_targets(
    arguments: &PositiveArgs,
    sampled: &[Sampled],
) -> Result<Vec<(Vec<String>, String)>, AppError> {
    let path = arguments.path.clone().unwrap_or_default();
    let mut names: Vec<String> = Vec::new();
    match &arguments.parameters {
        Some(asked) => {
            for name in asked {
                if !sampled.iter().any(|sample| sample.position(name).is_some()) {
                    return Err(AppError::not_found(format!(
                        "None of these samples has a parameter {name}."
                    )));
                }
                if !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        None => {
            for sample in sampled {
                for at in stains(sample) {
                    if !names.contains(&sample.names[at]) {
                        names.push(sample.names[at].clone());
                    }
                }
            }
        }
    }
    Ok(names.into_iter().map(|name| (path.clone(), name)).collect())
}

/// Gives the table the share in each gate, right after the first column of
/// its stain, and says how many columns that makes.
fn add_columns(table: &mut TableRecord, placed: &[Placed]) -> usize {
    let mut added = 0;
    for new in placed {
        let share = ColumnSpec::Statistic {
            path: new.gate.clone(),
            stat: "freq_parent".to_owned(),
            parameter: None,
            percentile: None,
            of: None,
        };
        if table.columns.iter().any(|column| column.value == share) {
            continue;
        }
        let after = table.columns.iter().position(|column| {
            matches!(
                &column.value,
                ColumnSpec::Statistic { path, parameter: Some(parameter), .. }
                    if *path == new.path && *parameter == new.parameter
            )
        });
        let column = ColumnRecord {
            value: share,
            rename: None,
            hidden: false,
        };
        table
            .columns
            .insert(after.map_or(table.columns.len(), |at| at + 1), column);
        added += 1;
    }
    added
}
