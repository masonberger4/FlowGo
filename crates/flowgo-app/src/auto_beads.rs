//! `gates.auto.beads`: the four gates on the peaks of a tube of Quantibrite
//! PE beads, placed from the events.
//!
//! The beads are outlined on scatter and each peak gets a range gate on the
//! PE parameter ([`flowgo_gate::auto_bead_gates`]). When the events do not
//! make four like peaks nothing is placed and the reply is the reason. When
//! the workspace has a qFACS setup, its bead run then uses the sample and the
//! gates, all in one step of undo, and the lot's PE per bead tell whether the
//! four peaks lie on a line.
//!
//! The gates are ordinary ones, each with the record of its rule
//! ([`crate::auto_record`]).

use std::collections::BTreeSet;

use flowgo_analysis::{AddChain, NamedRule};
use flowgo_gate::{
    AutoMethod, AutoSample, AutoStep, BeadCheck, BeadGates, EventMask, GateError, PopulationId, Shape,
    Tightness, auto_bead_gates,
};
use flowgo_journal::{Command, CommandError, Edit};
use flowgo_qfacs::{BeadCurve, DEFAULT_BEAD_R2_MIN, fit_beads};
use serde::{Deserialize, Serialize};

use crate::analysis::{Sampled, execute};
use crate::auto::{AutoKind, AutoTightness, reason_of, scales_for, usual_steps};
use crate::auto_record::{AddAuto, AutoRecord};
use crate::error::AppError;
use crate::gating::GateReport;
use crate::qfacs::{BEAD_GATES, BeadSource, KEY, QFACS_KIND, find_population, stored};
use crate::session::Session;

/// The population around the beads on scatter.
const BEADS: &str = "Beads";
/// A gate around the beads that keeps less than this share of the events is
/// worth a look.
const KEEPS: f64 = 0.5;

/// The arguments of `gates.auto.beads`. Everything left out comes from the
/// workspace's qFACS setup or is found.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct AutoBeadsArgs {
    /// The bead run of the setup the sample is; not needed when it has one.
    pub bead_run: Option<String>,
    /// The bead sample. Left out: the one chosen in the setup, else the only
    /// one that has "bead" in its name or no well.
    pub sample: Option<u64>,
    /// The PE parameter's short name. Left out: the setup's.
    pub parameter: Option<String>,
    /// The population that holds the beads, by name or path. Left out: the
    /// one named Beads, which is placed on scatter when there is none.
    pub inside: Option<String>,
}

/// One of the four gates.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BeadGateRow {
    /// Its population's name.
    pub name: String,
    /// Where the peak is highest.
    pub peak: f64,
    /// Where the gate begins and ends, in data units.
    pub from: f64,
    /// Its upper end.
    pub to: f64,
    /// Events in it.
    pub events: u64,
    /// The geometric mean of the parameter in it, as a run measures it.
    pub gmfi: Option<f64>,
}

/// The reply of `gates.auto.beads`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutoBeadsReport {
    /// The step, as every edit of gates reports it.
    #[serde(flatten)]
    pub report: GateReport,
    /// The bead sample.
    pub sample: u64,
    /// Its name.
    pub name: String,
    /// The parameter the peaks are on.
    pub parameter: String,
    /// The population the four gates are in, by name; none when they were
    /// placed on all the events.
    pub inside: Option<String>,
    /// Whether that population was placed by this step.
    pub inside_placed: bool,
    /// Events in it.
    pub events: u64,
    /// The four gates, Low to High.
    pub gates: Vec<BeadGateRow>,
    /// The bead run of the setup that now uses them.
    pub bead_run: Option<String>,
    /// The line of the bead run through the four peaks.
    pub line: Option<BeadCurve>,
    /// What is worth a look, in words.
    pub review: Vec<String>,
}

/// Why the peaks are worth a look, in words, and which of them the reason is about.
fn told(check: BeadCheck, names: &[String]) -> (Option<usize>, String) {
    let name = |at: usize| names.get(at).map_or("", String::as_str);
    match check {
        BeadCheck::Uneven { smallest, percent } => (
            Some(smallest),
            format!(
                "{} has {percent}% of the events of the largest peak. A bead tube holds about as many beads of each kind.",
                name(smallest)
            ),
        ),
        BeadCheck::Overlap { lower, percent } => (
            Some(lower),
            format!(
                "{} and {} run into each other: between them the density of events is still {percent}% of that at the lower peak.",
                name(lower),
                name(lower + 1)
            ),
        ),
        BeadCheck::Few { peak } => (Some(peak), format!("{} has fewer than 100 events.", name(peak))),
        BeadCheck::Others { percent } => (
            None,
            format!("{percent}% of the events make smaller peaks of their own, which were left out."),
        ),
        BeadCheck::Ceiling { percent } => (
            Some(names.len().saturating_sub(1)),
            format!(
                "{percent}% of the beads in {} have one same highest value: the detector was at its limit, so the peak reads too low.",
                name(names.len().saturating_sub(1))
            ),
        ),
        _ => (
            None,
            "The peaks are unlike those of a usual bead tube.".to_owned(),
        ),
    }
}

/// Adds the gate around the beads, the gates in it and, with a setup, the
/// setup that uses them.
struct AddBeads {
    outer: Option<AddAuto>,
    /// The four gates; their parent is `outer`'s when there is one.
    peaks: Vec<AddAuto>,
    setup: Option<Vec<u8>>,
}

impl Command for AddBeads {
    fn kind(&self) -> &str {
        "gates.auto.beads"
    }

    fn label(&self) -> String {
        "Gate bead peaks".to_owned()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        let outer = match &self.outer {
            Some(outer) => outer.add(edit)?.first().copied(),
            None => None,
        };
        for peak in &self.peaks {
            match outer {
                Some(parent) => peak.inside(parent).add(edit)?,
                None => peak.add(edit)?,
            };
        }
        if let Some(setup) = &self.setup {
            edit.put(QFACS_KIND, KEY, setup)?;
        }
        Ok(())
    }
}

impl Session {
    /// The samples that could be the bead tube: those with "bead" in the
    /// name, else those without a well.
    fn bead_tube(&self) -> Result<u64, AppError> {
        let rows = self.samples()?;
        let mut found: Vec<_> = rows
            .iter()
            .filter(|row| row.name.to_lowercase().contains("bead"))
            .collect();
        if found.is_empty() {
            found = rows
                .iter()
                .filter(|row| {
                    self.sampled(row.id)
                        .is_ok_and(|s| crate::qfacs::plate_well(&s).is_none())
                })
                .collect();
        }
        match found[..] {
            [one] => Ok(one.id),
            [] => Err(AppError::invalid(
                "No sample has bead in its name and every sample has a well. Choose the bead sample.",
            )),
            _ => Err(AppError::invalid(format!(
                "{} samples could be the bead tube: {}{}. Choose the bead sample.",
                found.len(),
                found
                    .iter()
                    .take(5)
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                if found.len() > 5 { " and others" } else { "" }
            ))),
        }
    }

    /// Gates the four peaks of a bead tube, as one step of undo.
    pub fn auto_beads(&self, arguments: &AutoBeadsArgs) -> Result<AutoBeadsReport, AppError> {
        let config = self.qfacs_config()?;
        let given = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let source = match (&config, given(&arguments.bead_run)) {
            (None, None) => None,
            (None, Some(_)) => {
                return Err(AppError::invalid(
                    "The workspace has no qFACS setup, so it has no bead run.",
                ));
            }
            (Some(config), wanted) => match (&config.beads[..], wanted) {
                ([], None) => None,
                ([one], None) => Some(one.clone()),
                (all, wanted) => {
                    let known = || {
                        all.iter()
                            .map(|b| b.bead_run.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    let found = all.iter().find(|b| Some(&b.bead_run) == wanted.as_ref());
                    Some(found.cloned().ok_or_else(|| {
                        AppError::invalid(format!("Say which bead run of the setup it is: {}.", known()))
                    })?)
                }
            },
        };
        let parameter = given(&arguments.parameter)
            .or_else(|| {
                let set = config.as_ref()?.setup.experiment.pe_parameter.trim().to_owned();
                (!set.is_empty()).then_some(set)
            })
            .ok_or_else(|| AppError::invalid("Choose the PE parameter the beads are measured on."))?;
        let id = match arguments.sample.or_else(|| source.as_ref()?.sample) {
            Some(id) => id,
            None => self.bead_tube()?,
        };
        let sample = self.sampled(id)?;
        let sample_name = sample.record.name.clone();
        let pe = sample.position(&parameter).ok_or_else(|| {
            AppError::not_found(format!("{sample_name} has no parameter named {parameter}."))
        })?;

        // The names the setup looks for; of a path, its last name.
        let names: Vec<String> = source
            .as_ref()
            .map_or_else(|| BEAD_GATES.map(str::to_owned), |s| s.gates.clone())
            .iter()
            .zip(BEAD_GATES)
            .map(|(spec, usual)| {
                let last = spec.rsplit('/').next().unwrap_or("").trim();
                if last.is_empty() {
                    usual.to_owned()
                } else {
                    last.to_owned()
                }
            })
            .collect();
        if names.iter().collect::<BTreeSet<_>>().len() < names.len() {
            return Err(AppError::invalid("The setup has one name for two bead gates."));
        }
        let population = |name: &str| {
            sample
                .def
                .iter()
                .flat_map(|def| def.populations())
                .filter(|(_, p)| p.name == name)
                .count()
        };
        if let Some(taken) = names.iter().find(|name| population(name) > 0) {
            return Err(AppError::invalid(format!(
                "{sample_name} already has a population named {taken}. FlowGo leaves gates that are there as they are: remove the bead gates first to have them placed again."
            )));
        }

        // The population to look in, or the scatter to find the beads on.
        let held = match given(&arguments.inside) {
            Some(spec) => Some(find_population(&sample, &spec)?),
            None if population(BEADS) > 0 => Some(find_population(&sample, BEADS)?),
            None => None,
        };
        let mut review = Vec::new();
        let scatter = if held.is_some() {
            None
        } else {
            let rows = self.parameter_rows(id)?;
            let usual = usual_steps(&rows, AutoTightness::Usual);
            let step = usual.iter().find(|step| step.kind == AutoKind::Cells);
            if step.is_none() {
                review.push(
                    "No forward and side scatter areas were found by name, so the gates are on all the events, debris included."
                        .to_owned(),
                );
            }
            step.map(|step| (step.x, step.y))
        };
        let mut wanted = vec![pe];
        wanted.extend(scatter.iter().flat_map(|(x, y)| [*x, *y]));
        let found = self.find_beads(&sample, held, scatter, pe, &wanted)?;

        // Names for what was found, and why it is worth a look.
        let label = |position: usize| sample.names[position].as_str();
        let outer = match (&found.beads, scatter) {
            (Some(beads), Some((x, y))) => {
                let fit = &beads.fit;
                let share = fit.inside_events as f64 / fit.parent_events.max(1) as f64;
                let reason = match fit.check {
                    Some(check) => Some(reason_of(check, fit)),
                    None if share < KEEPS => Some(format!(
                        "The gate around the beads keeps {:.0}% of the events.",
                        100.0 * share
                    )),
                    None => None,
                };
                review.extend(reason.iter().map(|reason| format!("{BEADS}: {reason}")));
                let level = AutoMethod::cells(Tightness::Usual).level().unwrap_or_default();
                Some(AddAuto {
                    records: vec![AutoRecord::beads(
                        level,
                        (label(x), label(y)),
                        &beads.gate,
                        fit,
                        reason,
                    )],
                    chain: AddChain {
                        tree: sample.key.clone(),
                        parent: None,
                        populations: vec![(
                            BEADS.to_owned(),
                            NamedRule::gate(beads.gate.clone(), &sample.names)?,
                        )],
                    },
                })
            }
            _ => None,
        };
        let reasons: Vec<_> = found.checks.iter().map(|check| told(*check, &names)).collect();
        let mut peaks = Vec::with_capacity(names.len());
        for (at, (peak, name)) in found.peaks.iter().zip(&names).enumerate() {
            let own: Vec<&str> = reasons
                .iter()
                .filter(|(of, _)| of.is_none_or(|of| of == at))
                .map(|(_, reason)| reason.as_str())
                .collect();
            let reason = (!own.is_empty()).then(|| own.join(" "));
            peaks.push(AddAuto {
                records: vec![AutoRecord::peak(
                    (at + 1, names.len()),
                    &parameter,
                    peak,
                    found.events,
                    reason,
                )],
                chain: AddChain {
                    tree: sample.key.clone(),
                    parent: held,
                    populations: vec![(name.clone(), NamedRule::gate(peak.gate.clone(), &sample.names)?)],
                },
            });
        }
        review.extend(reasons.into_iter().map(|(_, reason)| reason));

        let inside_placed = outer.is_some();
        let mut commands: Vec<Box<dyn Command + Send>> = Vec::new();
        self.store_scales(&sample, &wanted, &mut commands)?;
        let report = {
            let mut guard = self.lock();
            let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
            // The setup as it is now, with the bead run on these gates.
            let setup = match (&source, stored(open)?) {
                (Some(source), Some(mut config)) => {
                    let gates = [0, 1, 2, 3].map(|k| names[k].clone());
                    let used = BeadSource {
                        bead_run: source.bead_run.clone(),
                        sample: Some(id),
                        gates,
                    };
                    match config.beads.iter_mut().find(|b| b.bead_run == used.bead_run) {
                        Some(stored) => *stored = used,
                        None => config.beads.push(used),
                    }
                    Some(serde_json::to_vec(&config)?)
                }
                _ => None,
            };
            commands.push(Box::new(AddBeads { outer, peaks, setup }));
            execute(open, commands, "Gate bead peaks".to_owned(), None)?
        };

        // The peaks as a run will measure them, against the lot's values.
        let sample = self.sampled(id)?;
        let mut gates = Vec::with_capacity(names.len());
        for (peak, name) in found.peaks.iter().zip(&names) {
            let (from, to) = match &peak.gate.shape {
                Shape::Range { range, .. } => (range.min.unwrap_or(f64::MIN), range.max.unwrap_or(f64::MAX)),
                _ => (f64::MIN, f64::MAX),
            };
            let gmfi = self
                .qfacs_stat(&sample, name, &parameter, false)
                .ok()
                .and_then(|(_, gmfi)| gmfi);
            gates.push(BeadGateRow {
                name: name.clone(),
                peak: peak.at,
                from,
                to,
                events: peak.events,
                gmfi,
            });
        }
        let bead_run = source.map(|s| s.bead_run);
        let run = config.as_ref().and_then(|config| {
            let run = config
                .setup
                .beads
                .iter()
                .find(|b| Some(&b.bead_run) == bead_run.as_ref())?;
            Some((
                run,
                config.setup.experiment.bead_r2_min.unwrap_or(DEFAULT_BEAD_R2_MIN),
            ))
        });
        let mut line = None;
        if let Some((run, least)) = run.filter(|(run, _)| run.pe.iter().all(|pe| *pe > 0.0)) {
            let mut gmfi = [0.0; 4];
            for (value, gate) in gmfi.iter_mut().zip(&gates) {
                *value = gate.gmfi.unwrap_or(0.0);
            }
            line = fit_beads(&run.bead_run, run.pe, gmfi, least);
            match &line {
                None => review.push("A bead gate has no gMFI above 0, so there is no bead line.".to_owned()),
                Some(line) if line.qc != "PASS" => review.push(format!(
                    "The four peaks do not lie on the line the lot's PE per bead give ({}). See whether these are the right peaks, the right PE parameter and the right lot.",
                    line.qc
                )),
                Some(_) => {}
            }
        }
        Ok(AutoBeadsReport {
            report,
            sample: id,
            name: sample_name,
            parameter,
            inside: match held {
                Some(held) => sample
                    .def
                    .as_ref()
                    .and_then(|def| def.population(held))
                    .map(|p| p.name.clone()),
                None => inside_placed.then(|| BEADS.to_owned()),
            },
            inside_placed,
            events: found.events,
            gates,
            bead_run,
            line,
            review,
        })
    }

    /// The gates on the peaks of `pe`, in the population `held` or in the
    /// beads outlined on `scatter`.
    fn find_beads(
        &self,
        sample: &Sampled,
        held: Option<PopulationId>,
        scatter: Option<(usize, usize)>,
        pe: usize,
        wanted: &[usize],
    ) -> Result<BeadGates, AppError> {
        let name = &sample.record.name;
        let scales = scales_for(self, sample, wanted)?;
        let evaluated = match held {
            Some(_) => Some(self.evaluate(sample, wanted)?),
            None => None,
        };
        let (held_events, mut source) = match evaluated {
            Some((events, source)) => (Some(events), source),
            None => (None, self.source(sample, wanted)?),
        };
        let parent: Option<&EventMask> =
            match (held, &held_events) {
                (Some(id), Some(events)) => Some(events.mask(id).ok_or_else(|| {
                    AppError::not_found(format!("That population cannot be gated on {name}."))
                })?),
                _ => None,
            };
        let step = scatter.map(|(x, y)| AutoStep::new(BEADS, x, y, AutoMethod::cells(Tightness::Usual)));
        let mut events = AutoSample {
            scales: &scales,
            source: &mut source,
            parent,
        };
        match auto_bead_gates(step.as_ref(), pe, BEAD_GATES.len(), &mut events) {
            Ok(found) => Ok(found),
            Err(GateError::AutoGate(why)) => Err(AppError::invalid(format!(
                "FlowGo placed no bead gates on {name}, because it is not sure of the four peaks on {}: {why}.",
                sample.names[pe]
            ))),
            Err(other) => Err(other.into()),
        }
    }
}
