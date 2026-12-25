//! Automatic gates: the outline under the pointer, and a plate gated well
//! by well.
//!
//! Both come from [`flowgo_gate`]'s automatic placement and end as ordinary
//! polygon gates, stored, edited and undone like gates drawn by hand.
//!
//! * `gates.auto.preview` is FlowJo's Autogate tool: the outline of the
//!   cluster under a point, passing through that point. Nothing is stored;
//!   the interface shows the outline while the pointer moves and sends it
//!   to `gates.add` on a click.
//! * `gates.auto.plate` places a nested series of gates on many samples,
//!   each sample's gates fitted to its own events, as one step of undo.
//!
//! Both keep the rule that made a gate with it: see [`crate::auto_record`].

use std::collections::{BTreeMap, BTreeSet};

use flowgo_analysis::{AddChain, CacheSource, NamedRule, SetScale};
use flowgo_gate::{
    AutoFit, AutoGate, AutoMethod, AutoSample, AutoStep, Check, EventSource, GateError, OWN_FIT_EVENTS,
    ParameterId, Placement, PopulationId, Pulse, Scales, Tightness, auto_gate, auto_gate_kinds,
};
use flowgo_journal::Command;
use serde::{Deserialize, Serialize};

use crate::analysis::{Sampled, execute};
use crate::auto_record::{AddAuto, AutoRecord};
use crate::comp::is_raw_spectral;
use crate::error::AppError;
use crate::gating::{GateReport, GateSpec};
use crate::live_lines::{CellLines, LiveLines};
use crate::off_scale::{OffScale, PutDerivedRecord, Ready};
use crate::session::Session;
use crate::unsteady::Unsteady;

/// The arguments of `gates.auto.preview`.
#[derive(Debug, Deserialize)]
pub struct AutoPreviewArgs {
    /// The sample.
    pub sample: u64,
    /// The population shown on the plot, or nothing for all events.
    #[serde(default)]
    pub parent: Option<u64>,
    /// The parameter on the x axis.
    pub x: usize,
    /// The parameter on the y axis.
    pub y: usize,
    /// The point under the pointer, in data units.
    pub point: [f64; 2],
}

/// The reply of `gates.auto.preview`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutoPreview {
    /// The outline, ready for `gates.add`. Nothing when no gate can be
    /// placed there, such as where there are no events.
    pub gate: Option<GateSpec>,
    /// Events the outline selects.
    pub inside: u64,
    /// Events of the population it is placed in.
    pub of: u64,
}

/// What a step of `gates.auto.plate` looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoKind {
    /// The main cluster, without debris: cells on two scatter areas.
    Cells,
    /// The main band, without doublets: scatter area against its width or
    /// height.
    SingleCells,
    /// The cells with little of a viability dye (x) for their scatter (y).
    Live,
}

/// How tight the outline of a gate of `gates.auto.plate` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoTightness {
    /// With more of the sparse events around the cluster.
    Loose,
    /// Where hand-drawn gates usually sit.
    #[default]
    Usual,
    /// Only the dense middle of the cluster.
    Tight,
}

impl From<AutoTightness> for Tightness {
    fn from(tightness: AutoTightness) -> Tightness {
        match tightness {
            AutoTightness::Loose => Tightness::Loose,
            AutoTightness::Usual => Tightness::Usual,
            AutoTightness::Tight => Tightness::Tight,
        }
    }
}

/// One gate of the series `gates.auto.plate` places.
#[derive(Debug, Serialize, Deserialize)]
pub struct AutoStepSpec {
    /// What to look for.
    pub kind: AutoKind,
    /// The population's name. The kind's usual name when left out.
    #[serde(default)]
    pub name: Option<String>,
    /// The parameter on the x axis, by its position in the sample `like`.
    pub x: usize,
    /// The parameter on the y axis, by its position in the sample `like`.
    pub y: usize,
    /// How tight the outline is. The live gate is no outline: it lies in
    /// the gap between live and dead cells and takes only the usual.
    #[serde(default)]
    pub tightness: AutoTightness,
}

/// The arguments of `gates.auto.plate`.
#[derive(Debug, Deserialize)]
pub struct AutoPlateArgs {
    /// The sample whose parameter positions the steps use. The other
    /// samples are gated on their parameters of the same names.
    pub like: u64,
    /// The samples to gate.
    pub samples: Vec<u64>,
    /// The gates, outermost first. Each is placed inside the one before.
    pub steps: Vec<AutoStepSpec>,
    /// The column of the plate map that says which cells a well holds, so
    /// that each cell line gets a live gate of its own, and a sample with
    /// few events the single cells gate of its cell line. Found by its name
    /// when left out; empty for one line for all the samples.
    #[serde(default)]
    pub cell_lines: Option<String>,
}

/// A sample `gates.auto.plate` left as it was.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutoSkipped {
    /// The sample.
    pub sample: u64,
    /// Its name.
    pub name: String,
    /// Why it was not gated.
    pub reason: String,
}

/// A sample whose automatic gate is worth a look.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutoReview {
    /// The sample.
    pub sample: u64,
    /// Its name.
    pub name: String,
    /// The gate, by its population's name.
    pub gate: String,
    /// Why it is worth a look.
    pub reason: String,
}

/// The reason a gate is worth a look, in words.
pub(crate) fn reason_of(check: Check, fit: &AutoFit) -> String {
    let share = 100.0 * fit.inside_events as f64 / fit.parent_events.max(1) as f64;
    match check {
        Check::OnDebris => "Most of its events lie where other samples have their debris.".to_owned(),
        Check::Elsewhere => "Its cells scatter light unlike those of any other sample.".to_owned(),
        Check::KeepsLess { usual_percent } => {
            format!(
                "The gate keeps {share:.0}% of the events, against {usual_percent}% in the middle sample."
            )
        }
        Check::Edge { percent } => {
            format!("No gap to place the gate in: {percent}% of the events lie at its edge.")
        }
        Check::Between => {
            "Its cells form one group close to where other samples part live cells from dead ones.".to_owned()
        }
        Check::OneGroup => {
            "All its cells lie in one group on the dye, and too few samples, if any, show live and dead cells apart to go by, so they may all have taken up the dye. The gate keeps them.".to_owned()
        }
        Check::NoneOfItsOwn => {
            "It has no clear cluster to outline, so it was given the gate of other samples.".to_owned()
        }
        Check::Unlike => "Its live cells end at another amount of dye than in the other samples.".to_owned(),
        Check::MostlyDyed => format!(
            "The gate keeps {share:.0}% of the cells. The others took up the dye: most are dead, or live cells take it up too."
        ),
        Check::DyedLookDead { percent } => format!(
            "The gate keeps {share:.0}% of the cells. The others took up the dye and have {}% less forward scatter for their side scatter, as dead cells do.",
            100 - percent.min(100)
        ),
        Check::KeepsSmall { percent } => format!(
            "The gate keeps {share:.0}% of the cells, and they may be debris: their forward scatter is {percent}% of that of the others, which took up the dye."
        ),
        _ => "The gate does not fit the rest of the plate.".to_owned(),
    }
}

/// Whether a parameter is a forward scatter area (true) or a side scatter
/// area (false), as BD (FSC-A, SSC-A) and the ZE5 (FS00-A, SS01-A) name them.
fn scatter_area(name: &str) -> Option<bool> {
    let name = name.to_ascii_uppercase();
    let is = |stem: &str| {
        name.strip_prefix(stem)
            .is_some_and(|rest| rest.starts_with(|c: char| c == 'C' || c.is_ascii_digit()))
    };
    match name.ends_with("-A") {
        true if is("FS") => Some(true),
        true if is("SS") => Some(false),
        _ => None,
    }
}

/// What a parameter shows of a pulse, by its name: its width ("FSC-W",
/// "SpectralEventWidth") or its height ("FSC-H").
fn pulse_of(name: &str) -> Option<Pulse> {
    let name = name.to_ascii_uppercase();
    if name.ends_with("-W") || name.ends_with("WIDTH") {
        Some(Pulse::Width)
    } else {
        name.ends_with("-H").then_some(Pulse::Height)
    }
}

/// A sample's parameter as [`usual_steps`] reads it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ParameterRow {
    /// Its position in the sample.
    pub position: usize,
    /// Its short name.
    pub name: String,
    /// Its longer label.
    pub label: Option<String>,
    /// One more than the largest value it can hold, where that is known.
    pub range: Option<f64>,
    /// Whether FlowGo works it out: a compensated, unmixed or derived one.
    pub calculated: bool,
}

/// Whether a name or label is that of a viability dye.
pub(crate) fn viability(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let word = |word: &str| {
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|part| part == word)
    };
    [
        "live", "dead", "viab", "zombie", "fvs", "fvd", "l/d", "7aad", "7-aad", "dapi", "sytox", "draq7",
    ]
    .iter()
    .any(|mark| text.contains(mark))
        || word("ld")
        || word("pi")
}

/// The gates a plate usually starts with, on the parameters their names
/// give away: cells on forward against side scatter area, single cells on
/// forward scatter area against its width or else its height, and live cells
/// on a viability dye against side scatter area. A gate whose parameters are
/// not found is left out. Where a matrix gives the dye's own amount, that is
/// used in place of the detector.
///
/// The "Auto gate plate" box starts from the same rule (`usualRows` in
/// `app/src/plot/plateGates.ts`); `tests/data/usual-gates.json` holds both to
/// the same answers.
pub fn usual_steps(parameters: &[ParameterRow], tightness: AutoTightness) -> Vec<AutoStepSpec> {
    let find = |test: &dyn Fn(&ParameterRow) -> bool| parameters.iter().find(|p| test(p)).map(|p| p.position);
    let named = |name: String| find(&|p| p.name.eq_ignore_ascii_case(&name));
    let forward = parameters.iter().find(|p| scatter_area(&p.name) == Some(true));
    let side = find(&|p| scatter_area(&p.name) == Some(false));
    let narrow = forward.and_then(|area| {
        let stem = &area.name[..area.name.len() - 2];
        named(format!("{stem}-W")).or_else(|| named(format!("{stem}-H")))
    });
    let dyed = |p: &ParameterRow| {
        let name = p.name.to_ascii_uppercase();
        name.ends_with("-A")
            && scatter_area(&name).is_none()
            && (viability(&p.name) || p.label.as_deref().is_some_and(viability))
    };
    let dye = find(&|p| p.calculated && dyed(p)).or_else(|| find(&dyed));
    let forward = forward.map(|p| p.position);
    let step = |kind, x: Option<usize>, y: Option<usize>, tightness| {
        Some(AutoStepSpec {
            kind,
            name: None,
            x: x?,
            y: y?,
            tightness,
        })
    };
    [
        step(AutoKind::Cells, forward, side, tightness),
        step(AutoKind::SingleCells, forward, narrow, tightness),
        step(AutoKind::Live, dye, side, AutoTightness::Usual),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The reply of `gates.auto.plate`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutoPlateReport {
    /// The step, as every edit of gates reports it.
    #[serde(flatten)]
    pub report: GateReport,
    /// Samples that were given gates.
    pub gated: usize,
    /// Of those, the samples that had too few events for a fit of their
    /// own somewhere in the series and share the gate fitted to all the
    /// samples together.
    pub shared: usize,
    /// Of those, the samples whose live gate was set by the width of the
    /// live cluster, because too few of the samples fitted together, or
    /// none, show a dead one apart.
    pub lone: usize,
    /// Of those, the samples whose cells form one group on the viability
    /// dye, so that the gap of the other samples placed their live gate.
    pub borrowed: usize,
    /// The live gates that are on a corrected dye, because some samples
    /// hold cells too bright for the instrument.
    pub off_scale: Vec<OffScale>,
    /// Which cell lines have a live line of their own. `None` when no live
    /// gate was placed.
    pub live_lines: Option<LiveLines>,
    /// The gates worth a look, sample by sample, and why.
    pub review: Vec<AutoReview>,
    /// Samples left as they were, and why.
    pub skipped: Vec<AutoSkipped>,
}

/// The stored scales of a sample with FlowGo's defaults for `positions`
/// that have none.
pub(crate) fn scales_for(
    session: &Session,
    sample: &Sampled,
    positions: &[usize],
) -> Result<Scales, AppError> {
    let mut scales = sample.resolved.scales.clone();
    for position in positions {
        if scales.get(*position).is_none() {
            scales = scales.with(*position, session.scale_at(sample, *position)?.0);
        }
    }
    Ok(scales)
}

/// The gates of samples that are fitted together.
fn fit_group(
    steps: &[AutoStep],
    group: &mut [Ready],
    kinds: &[Option<usize>],
) -> Result<Vec<Vec<AutoGate>>, GateError> {
    let mut samples: Vec<AutoSample<'_, CacheSource>> = group
        .iter_mut()
        .map(|ready| AutoSample {
            scales: &ready.scales,
            source: &mut ready.source,
            parent: None,
        })
        .collect();
    auto_gate_kinds(steps, &mut samples, kinds, OWN_FIT_EVENTS)
}

impl Session {
    /// The outline of the cluster under a point of a plot, passing through
    /// that point. Nothing is stored.
    pub fn auto_preview(&self, arguments: &AutoPreviewArgs) -> Result<AutoPreview, AppError> {
        let sample = self.sampled(arguments.sample)?;
        let (x, y) = (arguments.x, arguments.y);
        sample.check(x)?;
        sample.check(y)?;
        if x == y {
            return Err(AppError::invalid(
                "An automatic gate needs two different parameters.",
            ));
        }
        let scales = scales_for(self, &sample, &[x, y])?;
        let (held, mut source) = match arguments.parent {
            Some(_) => {
                let (held, source) = self.evaluate(&sample, &[x, y])?;
                (Some(held), source)
            }
            None => (None, self.source(&sample, &[x, y])?),
        };
        let parent = match (arguments.parent, &held) {
            (Some(id), Some(held)) => Some(held.mask(PopulationId(id)).ok_or_else(|| sample.not_shown(id))?),
            _ => None,
        };
        let step = AutoStep::new("", x, y, AutoMethod::contour_through(arguments.point));
        let mut samples = [AutoSample {
            scales: &scales,
            source: &mut source,
            parent,
        }];
        match auto_gate(&step, &mut samples) {
            Ok(found) => Ok(AutoPreview {
                gate: Some(GateSpec::of(&found.gate.shape)),
                inside: found.fit.inside_events,
                of: found.fit.parent_events,
            }),
            // No gate fits there: an empty part of the plot, or too few events.
            Err(GateError::AutoGate(_)) => Ok(AutoPreview {
                gate: None,
                inside: 0,
                of: parent.map_or(source.event_count(), |mask| mask.count()),
            }),
            Err(other) => Err(other.into()),
        }
    }

    /// Places a nested series of automatic gates on each of the samples,
    /// fitted to that sample's own events, as one step of undo.
    ///
    /// Every gate is first fitted to all the samples together and then to
    /// each sample around that result, so a sparse well cannot land on a
    /// different population than the rest of the plate. Gates that do not
    /// fit the rest of the plate all the same are listed for review. A sample is left as
    /// it was, and listed with the reason, when it lacks a parameter, when
    /// its file cannot be read, or when it already has a population at the
    /// top of its tree with the name of the first gate.
    pub fn auto_plate(&self, arguments: AutoPlateArgs) -> Result<AutoPlateReport, AppError> {
        if arguments.steps.is_empty() {
            return Err(AppError::invalid("Choose at least one gate to place."));
        }
        // What each step is called and which parameters it is on, by name.
        let like = self.sampled(arguments.like)?;
        let mut named: Vec<(String, String, String, (AutoMethod, AutoTightness))> = Vec::new();
        for step in &arguments.steps {
            like.check(step.x)?;
            like.check(step.y)?;
            if step.x == step.y {
                return Err(AppError::invalid(
                    "An automatic gate needs two different parameters.",
                ));
            }
            let (usual, method) = match step.kind {
                AutoKind::Cells => ("Cells", AutoMethod::cells(step.tightness.into())),
                AutoKind::SingleCells => (
                    "Single Cells",
                    AutoMethod::single_cells(step.tightness.into(), pulse_of(&like.names[step.y])),
                ),
                AutoKind::Live if step.tightness == AutoTightness::Usual => ("Live", AutoMethod::Live),
                AutoKind::Live => {
                    return Err(AppError::invalid(
                        "The live gate lies in the gap between live and dead cells, so it cannot be made looser or tighter.",
                    ));
                }
            };
            let name = step
                .name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .unwrap_or(usual);
            named.push((
                name.to_owned(),
                like.names[step.x].clone(),
                like.names[step.y].clone(),
                (method, step.tightness),
            ));
        }

        let has_live = named
            .iter()
            .any(|(_, _, _, (method, _))| matches!(method, AutoMethod::Live));
        // Samples with few events borrow the single cells of their cell line.
        let by_line = named.iter().any(|(_, _, _, (method, _))| {
            matches!(method, AutoMethod::Live | AutoMethod::SingleCells { .. })
        });
        let mut lines = if by_line {
            self.cell_lines(&arguments.samples, arguments.cell_lines.as_deref())?
        } else {
            CellLines::default()
        };

        // The samples are copied out so that the workspace is not held
        // while events are read. Samples whose parameters sit at the same
        // positions are fitted together.
        let mut skipped: Vec<AutoSkipped> = Vec::new();
        let mut groups: BTreeMap<Vec<(ParameterId, ParameterId)>, Vec<Ready>> = BTreeMap::new();
        let mut ids = arguments.samples.clone();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let sample = self.sampled(id)?;
            let mut skip = |reason: String| {
                skipped.push(AutoSkipped {
                    sample: id,
                    name: sample.record.name.clone(),
                    reason,
                });
            };
            let first = &named[0].0;
            let taken = sample.def.as_ref().is_some_and(|def| {
                def.populations()
                    .any(|(_, population)| population.parent.is_none() && &population.name == first)
            });
            if taken {
                skip(format!("It already has a population named {first}."));
                continue;
            }
            let mut positions = Vec::with_capacity(named.len());
            let mut missing = None;
            for (_, x, y, _) in &named {
                match (sample.position(x), sample.position(y)) {
                    (Some(x), Some(y)) => positions.push((x, y)),
                    (None, _) => missing = Some(x),
                    (_, None) => missing = Some(y),
                }
            }
            if let Some(name) = missing {
                skip(format!("It has no parameter named {name}."));
                continue;
            }
            let wanted: Vec<ParameterId> = positions.iter().flat_map(|(x, y)| [*x, *y]).collect();
            let ready = scales_for(self, &sample, &wanted)
                .and_then(|scales| Ok((scales, self.source(&sample, &wanted)?)));
            match ready {
                Ok((scales, source)) => groups.entry(positions).or_default().push(Ready {
                    sample,
                    scales,
                    source,
                }),
                Err(error) => skip(error.message.clone()),
            }
        }

        let mut commands: Vec<Box<dyn Command + Send>> = Vec::new();
        let mut review: Vec<AutoReview> = Vec::new();
        let mut off_scale: Vec<OffScale> = Vec::new();
        let (mut gated, mut shared, mut lone, mut borrowed) = (0, 0, 0, 0);
        let requested: BTreeSet<u64> = arguments.samples.iter().copied().collect();
        for (positions, mut group) in groups {
            // The forward and side scatter areas, from the gate placed on both.
            let size = named
                .iter()
                .zip(&positions)
                .find_map(|((_, x_name, y_name, _), &(x, y))| {
                    match (scatter_area(x_name)?, scatter_area(y_name)?) {
                        (true, false) => Some((x, y)),
                        (false, true) => Some((y, x)),
                        _ => None,
                    }
                });
            let mut steps: Vec<AutoStep> = named
                .iter()
                .zip(&positions)
                .map(|((name, _, _, (method, _)), (x, y))| AutoStep {
                    size,
                    ..AutoStep::new(name, *x, *y, method.clone())
                })
                .collect();
            let kinds: Vec<Option<usize>> = group.iter().map(|ready| lines.kind(ready.sample.id)).collect();
            let mut fitted = fit_group(&steps, &mut group, &kinds);
            // Where all the cells lie in one group, other samples may say
            // whether it took up the dye.
            let first_live = steps
                .iter()
                .position(|step| matches!(step.method, AutoMethod::Live));
            let mut elsewhere = None;
            if let (Some(live), Ok(series)) = (first_live, &fitted)
                && series
                    .iter()
                    .any(|gates| gates[live].fit.check == Some(Check::OneGroup))
                && let Some((gap, from)) =
                    self.live_gap_elsewhere(&steps, live, &group[0].sample, &requested)?
            {
                steps[live].gap = Some(gap);
                fitted = fit_group(&steps, &mut group, &kinds);
                lines.settled_by(from);
                elsewhere = Some(from);
            }
            let mut series = match fitted {
                Ok(series) => series,
                Err(GateError::AutoGate(why)) => {
                    for ready in &group {
                        skipped.push(AutoSkipped {
                            sample: ready.sample.id,
                            name: ready.sample.record.name.clone(),
                            reason: format!("No gate could be placed: {why}."),
                        });
                    }
                    continue;
                }
                Err(other) => return Err(other.into()),
            };
            if let Some(live) = first_live
                && is_raw_spectral(&group[0].sample, positions[live].0)
            {
                lines.on_raw_detector(&named[live].1);
            }
            // The first live gate on a dye against a side scatter is placed
            // again where some cells are too bright to unmix.
            let live = named.iter().position(|(_, _, y, (method, _))| {
                matches!(method, AutoMethod::Live) && scatter_area(y).is_some()
            });
            let corrected = match live {
                Some(live) => self.correct_live(&steps, live, &mut group, &mut series, &kinds)?,
                None => None,
            }
            .unwrap_or_default();
            for record in &corrected.new {
                commands.push(Box::new(PutDerivedRecord(record.clone())));
            }
            off_scale.extend(corrected.report);
            let wanted: Vec<ParameterId> = positions.iter().flat_map(|(x, y)| [*x, *y]).collect();
            let together = group.len();
            let said = match first_live {
                Some(live) => {
                    let fits: Vec<(u64, AutoFit)> = group
                        .iter()
                        .zip(&series)
                        .map(|(ready, gates)| (ready.sample.id, gates[live].fit))
                        .collect();
                    lines.judge(&fits)
                }
                None => Vec::new(),
            };
            for (at, (ready, gates)) in group.iter_mut().zip(series).enumerate() {
                let unsteady = match live {
                    Some(live) => self.unsteady(ready, &gates, live, positions[live])?,
                    None => None,
                };
                self.store_scales(&ready.sample, &wanted, &mut commands)?;
                let own = corrected.samples.get(at).cloned().flatten();
                // The names by position, with that of the corrected dye.
                let mut names = ready.sample.names.clone();
                if let Some(live) = live.filter(|_| !corrected.samples.is_empty()) {
                    let dye = &named[live].1;
                    names.resize(corrected.position, String::new());
                    names.push(own.as_ref().map_or(dye, |own| &own.name).clone());
                }
                if let Some(own) = &own {
                    commands.push(Box::new(SetScale {
                        tree: ready.sample.key.clone(),
                        parameter: own.name.clone(),
                        scale: ready.scales.get(corrected.position).cloned(),
                        nudge: false,
                    }));
                }
                gated += 1;
                shared += usize::from(gates.iter().any(|gate| gate.fit.pooled));
                let placed =
                    |placement| usize::from(gates.iter().any(|gate| gate.fit.placement == placement));
                lone += placed(Placement::Spread);
                borrowed += placed(Placement::Shared);
                let mut populations = Vec::with_capacity(gates.len());
                let mut records = Vec::with_capacity(gates.len());
                for (step, (found, (_, x, y, (method, tightness)))) in
                    gates.into_iter().zip(&named).enumerate()
                {
                    let own = own.as_ref().filter(|_| live == Some(step));
                    let x = own.map_or(x, |own| &own.name);
                    let said = said.get(at).filter(|_| first_live == Some(step));
                    let check = found.fit.check.filter(|_| !said.is_some_and(|said| said.covers));
                    let doubts = [
                        check.map(|check| reason_of(check, &found.fit)),
                        said.and_then(|said| said.doubt.clone()),
                        own.and_then(|own| own.cells.doubt(found.fit.inside_events)),
                        unsteady
                            .as_ref()
                            .filter(|_| live == Some(step))
                            .map(Unsteady::doubt),
                    ];
                    let doubts: Vec<String> = doubts.into_iter().flatten().collect();
                    let reason = (!doubts.is_empty()).then(|| doubts.join(" "));
                    review.extend(reason.iter().map(|reason| AutoReview {
                        sample: ready.sample.id,
                        name: ready.sample.record.name.clone(),
                        gate: found.name.clone(),
                        reason: reason.clone(),
                    }));
                    let record = AutoRecord::placed(
                        (method, *tightness),
                        (x, y),
                        &found.gate,
                        &found.fit,
                        together,
                        reason,
                    );
                    let line = match method {
                        AutoMethod::Live => lines.placed(ready.sample.id, &found.fit),
                        AutoMethod::SingleCells { .. } if found.fit.of_kind => lines.lent_to(ready.sample.id),
                        _ => None,
                    };
                    let few = lines.few(&found.fit);
                    records.push(record.map(|record| {
                        record
                            .with_few(few)
                            .with_off_scale(own.map(|own| &own.cells))
                            .with_cell_line(line)
                            .with_said(said, elsewhere.filter(|_| said.is_some()))
                    }));
                    populations.push((found.name, NamedRule::gate(found.gate, &names)?));
                }
                commands.push(Box::new(AddAuto {
                    chain: AddChain {
                        tree: ready.sample.key.clone(),
                        parent: None,
                        populations,
                    },
                    records,
                }));
            }
        }

        let label = match gated {
            1 => "Auto gate 1 sample".to_owned(),
            count => format!("Auto gate {count} samples"),
        };
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        // One command would keep its own label, so the step is always a batch.
        let report = if commands.is_empty() {
            execute(open, commands, label, None)?
        } else {
            let batch: Box<dyn Command + Send> =
                Box::new(flowgo_analysis::Batch::new(label.clone(), commands));
            execute(open, vec![batch], label, None)?
        };
        Ok(AutoPlateReport {
            report,
            gated,
            shared,
            lone,
            borrowed,
            off_scale,
            live_lines: (has_live && gated > 0).then(|| lines.report()),
            review,
            skipped,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_and_heights_are_known_by_name() {
        for (name, pulse) in [
            ("FSC-W", Some(Pulse::Width)),
            ("SpectralEventWidth", Some(Pulse::Width)),
            ("FS00-H", Some(Pulse::Height)),
            ("SSC-A", None),
        ] {
            assert_eq!(pulse_of(name), pulse, "{name}");
        }
    }

    /// The interface's own rule is held to the same file.
    #[test]
    fn the_usual_gates_are_found_by_name() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../tests/data/usual-gates.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let parameters: Vec<ParameterRow> = case["parameters"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(position, p)| ParameterRow {
                    position,
                    name: p["name"].as_str().unwrap().to_owned(),
                    label: p["label"].as_str().map(str::to_owned),
                    range: None,
                    calculated: p["calculated"] == true,
                })
                .collect();
            let steps: Vec<serde_json::Value> = usual_steps(&parameters, AutoTightness::Usual)
                .iter()
                .map(|step| {
                    let kind = match step.kind {
                        AutoKind::Cells => "cells",
                        AutoKind::SingleCells => "single_cells",
                        AutoKind::Live => "live",
                    };
                    serde_json::json!([kind, step.x, step.y])
                })
                .collect();
            assert_eq!(serde_json::json!(steps), case["steps"], "{}", case["about"]);
        }
    }

    #[test]
    fn scatter_areas_are_known_by_name() {
        for (name, forward) in [
            ("FSC-A", Some(true)),
            ("FS00-A", Some(true)),
            ("SSC (Violet)-A", Some(false)),
            ("SS01-A", Some(false)),
            ("FSC-H", None),
            ("FS00-W", None),
            ("FL21-A", None),
            ("SSEA-A", None),
        ] {
            assert_eq!(scatter_area(name), forward, "{name}");
        }
    }
}
