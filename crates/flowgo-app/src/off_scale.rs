//! The live gate of cells that are too bright for the instrument.
//!
//! Unmixing gives such cells a viability dye far below zero, so a live gate
//! on the unmixed dye keeps them whatever their state. Where a plate has
//! them, `gates.auto.plate` places the live gate on a derived parameter
//! instead: the unmixed dye for cells on scale, and for the others the dye
//! as [`flowgo_comp::own_light`] reads it on the detectors that the bright
//! stain does not reach. Its formula is an ordinary one, so the gate can be
//! moved, copied and looked into like any other, and one event's value opens
//! to its math. The matrix and the unmixed values stay as they are.
//!
//! Cells whose dye cannot be read are given a value above every live gate:
//! they are left out and counted, never kept without a word.
//!
//! An event is off scale in a detector when its height is near the top of
//! what the instrument can measure. The area of a clipped pulse is no sign:
//! it still grows with the length of the pulse. A detector without a height
//! is off scale at the top of its own range.

use flowgo_analysis::{CacheSource, Formula};
use flowgo_comp::SpilloverMatrix;
use flowgo_comp::own_light::{self, Cells, KnownCells, Reading};
use flowgo_gate::{
    AutoGate, AutoSample, AutoStep, CHUNK_EVENTS, EventMask, EventSource, GateError, OWN_FIT_EVENTS,
    ParameterId, Scales, auto_gate_each, auto_gate_kinds, auto_members,
};
use flowgo_journal::{Command, CommandError, Edit};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::derived::{self, DERIVED_KIND, DerivedRecord};
use crate::error::AppError;
use crate::off_scale_results::WORTH_SAYING;
use crate::session::Session;

/// The share of a height's range from which on it is off scale. On the
/// BD FACSDiscover A8 clipped heights pile up at 0.92 to 0.96 of the range.
const TOP: f64 = 0.885;
/// Heights are looked at only for detectors with an area of at least this
/// share of the largest one of the plate.
const WORTH_A_LOOK: f64 = 0.05;
/// The corrected dye is used when a sample holds this share of cells off
/// scale, and this many.
const SHARE: f64 = 0.01;
const EVENTS: usize = 20;
/// The most cells taken from a plate to learn from.
const KNOWN_CELLS: usize = 80_000;
const OFF_CELLS: usize = 40_000;
/// How much worse an earlier reading may do on the cells on scale and still
/// be used again, and the share of the cells off scale it must tell as the
/// new one does.
const AS_GOOD: f64 = 0.01;
const TOLD_ALIKE: f64 = 0.95;
/// The value of a cell whose dye cannot be read: above every live gate.
const UNREADABLE: &str = "1000000000";

/// What a derived parameter that corrects a dye was made of, kept with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Corrects {
    /// The unmixed dye it stands for.
    pub dye: String,
    /// The parameters that tell a cell off scale, and from where on.
    pub limits: Vec<(String, f64)>,
    /// The detectors the dye is read on instead, and what each counts.
    /// Empty when it cannot be read.
    pub read_on: Vec<(String, f64)>,
    /// The scatter a cell is measured by.
    pub size: String,
    /// What each unit of it adds.
    pub per_size: f64,
}

/// What `gates.auto.plate` did about cells off scale, for one matrix.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OffScale {
    /// The derived parameter the live gates are on.
    pub parameter: String,
    /// The unmixed dye it stands for.
    pub dye: String,
    /// The samples that hold such cells.
    pub samples: usize,
    /// These cells, in the population the live gate is placed in.
    pub cells: u64,
    /// Those the live gates keep.
    pub kept: u64,
    /// The detectors they are off scale in.
    pub detectors: Vec<String>,
    /// The detectors their dye was read on. Empty when it cannot be read,
    /// and then none is kept.
    pub read_on: Vec<String>,
}

/// The cells off scale of one sample, as its live gate's record keeps them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct OffScaleCells {
    pub(crate) dye: String,
    pub(crate) cells: u64,
    pub(crate) kept: u64,
    pub(crate) detectors: Vec<String>,
    pub(crate) read_on: Vec<String>,
}

impl OffScaleCells {
    /// Why a live gate that keeps `inside` cells is worth a look, when many
    /// of them are off scale: the results then rest on cells whose state is
    /// the hardest to tell and whose stain reads too low.
    pub(crate) fn doubt(&self, inside: u64) -> Option<String> {
        let share = 100.0 * self.kept as f64 / inside.max(1) as f64;
        (share >= WORTH_SAYING).then(|| {
            format!(
                "{share:.0}% of the cells it keeps are off the instrument's scale, so {}.",
                if share > 50.0 {
                    "the median of their stain is only a lower limit"
                } else {
                    "the median of their stain depends on whether they are live"
                }
            )
        })
    }
}

/// A sample whose gates are being placed.
pub(crate) struct Ready {
    pub(crate) sample: Sampled,
    pub(crate) scales: Scales,
    pub(crate) source: CacheSource,
}

/// A live gate on a corrected dye, for one sample.
#[derive(Clone)]
pub(crate) struct Corrected {
    /// The derived parameter's name.
    pub(crate) name: String,
    pub(crate) cells: OffScaleCells,
}

/// What the live gates of a group were placed on.
#[derive(Default)]
pub(crate) struct Placed {
    /// By sample of the group, where its live gate is on a corrected dye.
    pub(crate) samples: Vec<Option<Corrected>>,
    /// The position the corrected dye has in the gates.
    pub(crate) position: ParameterId,
    /// The derived parameters to store.
    pub(crate) new: Vec<DerivedRecord>,
    pub(crate) report: Vec<OffScale>,
}

/// Stores a derived parameter as part of a step.
pub(crate) struct PutDerivedRecord(pub(crate) DerivedRecord);

impl Command for PutDerivedRecord {
    fn kind(&self) -> &str {
        "derived.create"
    }

    fn label(&self) -> String {
        format!("Create derived parameter {}", self.0.name)
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        let id = edit.new_id();
        edit.put(DERIVED_KIND, &id.to_string(), &serde_json::to_vec(&self.0)?)?;
        Ok(())
    }
}

/// The cells of one sample that are off scale somewhere.
struct Marks {
    parent: EventMask,
    /// Each such event, and the detectors of the matrix it is off scale in.
    events: Vec<(usize, Vec<bool>)>,
}

/// The samples of a group that share a matrix.
struct Sharing {
    matrix: SpilloverMatrix,
    /// Which result of the matrix the dye is.
    dye: usize,
    /// Positions in the group.
    members: Vec<usize>,
    /// The detectors of the matrix, as positions in a sample.
    detectors: Vec<ParameterId>,
    /// Where each detector shows that it is off scale: a parameter and the
    /// limit.
    tops: Vec<Option<(ParameterId, f64)>>,
}

impl Session {
    /// Places the live gate `steps[live]` and those after it again, on a
    /// corrected dye, where a group has enough cells off scale. `series`
    /// holds the gates of the whole group and is changed in place. `kinds` has
    /// the cell line of each, as a number.
    pub(crate) fn correct_live(
        &self,
        steps: &[AutoStep],
        live: usize,
        group: &mut [Ready],
        series: &mut [Vec<AutoGate>],
        kinds: &[Option<usize>],
    ) -> Result<Option<Placed>, AppError> {
        let (dye, size) = (steps[live].x, steps[live].y);
        let sharing = self.sharing(group, dye)?;
        if sharing.is_empty() {
            return Ok(None);
        }
        let mut parents: Vec<Option<EventMask>> = Vec::with_capacity(group.len());
        for (ready, gates) in group.iter_mut().zip(series.iter()) {
            let mut parent: Option<EventMask> = None;
            for gate in &gates[..live] {
                let mut sample = AutoSample {
                    scales: &ready.scales,
                    source: &mut ready.source,
                    parent: parent.as_ref(),
                };
                parent = Some(auto_members(&gate.gate, &mut sample)?);
            }
            parents.push(parent);
        }

        let position = group
            .iter()
            .map(|ready| ready.sample.names.len())
            .max()
            .unwrap_or(0);
        let mut placed = Placed {
            samples: vec![None; group.len()],
            position,
            ..Placed::default()
        };
        let mut formulas: Vec<String> = vec![format!("[{}]", group[0].sample.names[dye]); group.len()];
        let mut marked: Vec<Option<Marks>> = group.iter().map(|_| None).collect();
        for shared in &sharing {
            let marks = self.marks(shared, group, &parents)?;
            let rows: Vec<Vec<bool>> = marks
                .iter()
                .flat_map(|marks| marks.events.iter().map(|(_, off)| off.clone()))
                .collect();
            let bright = own_light::too_bright(&shared.matrix, shared.dye, &rows);
            let too_bright = |off: &[bool]| bright.detectors.iter().any(|d| off[*d]);
            let mut marks = marks;
            for marks in &mut marks {
                marks.events.retain(|(_, off)| too_bright(off));
            }
            let enough = marks.iter().any(|marks| {
                let cells = marks.events.len();
                cells >= EVENTS && cells as f64 >= SHARE * marks.parent.count() as f64
            });
            if !enough {
                continue;
            }
            let names = &group[shared.members[0]].sample.names;
            let limits: Vec<(String, f64)> = bright
                .detectors
                .iter()
                .filter_map(|d| shared.tops[*d])
                .map(|(at, limit)| (names[at].clone(), limit))
                .collect();
            let base = Corrects {
                dye: names[dye].clone(),
                limits,
                read_on: Vec::new(),
                size: names[size].clone(),
                per_size: 0.0,
            };
            let label = {
                let (label, _) = group[shared.members[0]].sample.described(dye);
                label.unwrap_or(&names[dye]).replace(['[', ']'], "")
            };
            let learned = self.learn(shared, (dye, size), &bright.stains, &steps[live], group, &marks)?;
            let Some(Learned {
                off,
                off_marks,
                known,
                line,
            }) = learned
            else {
                continue;
            };
            let reading = own_light::read(&shared.matrix, shared.dye, &off, &off_marks, &known, line);
            let record =
                self.corrected_dye(shared, base, reading, (&known, &off), line, &label, &placed.new)?;
            let Some((record, is_new)) = record else { continue };
            if let Some(corrects) = &record.corrects {
                let detectors = |named: &[(String, f64)]| -> Vec<String> {
                    named.iter().map(|(name, _)| name.clone()).collect()
                };
                let read_on = detectors(&corrects.read_on);
                let off_in: Vec<String> = bright
                    .detectors
                    .iter()
                    .map(|d| shared.matrix.detectors()[*d].clone())
                    .collect();
                for (&member, marks) in shared.members.iter().zip(marks) {
                    formulas[member].clone_from(&record.formula);
                    placed.samples[member] = Some(Corrected {
                        name: record.name.clone(),
                        cells: OffScaleCells {
                            dye: corrects.dye.clone(),
                            cells: marks.events.len() as u64,
                            kept: 0,
                            detectors: off_in.clone(),
                            read_on: read_on.clone(),
                        },
                    });
                    marked[member] = Some(marks);
                }
                placed.report.push(OffScale {
                    parameter: record.name.clone(),
                    dye: corrects.dye.clone(),
                    samples: 0,
                    cells: 0,
                    kept: 0,
                    detectors: off_in,
                    read_on,
                });
            }
            if is_new {
                placed.new.push(record);
            }
        }
        if placed.report.is_empty() {
            return Ok(None);
        }

        // The live gates again, and those inside them, on the corrected dye.
        let mut wanted: Vec<ParameterId> = steps[live..].iter().flat_map(|step| [step.x, step.y]).collect();
        wanted.extend(
            steps[live..]
                .iter()
                .filter_map(|step| step.size)
                .flat_map(|(x, y)| [x, y]),
        );
        let cache = self.cache()?;
        for (ready, formula) in group.iter_mut().zip(&formulas) {
            let bound = Formula::parse(formula)
                .and_then(|formula| formula.bind(&ready.sample.names))
                .map_err(AppError::from)?;
            let mut needed = wanted.clone();
            needed.extend(bound.inputs());
            let mut source = self.source(&ready.sample, &needed)?;
            source.add_derived(&cache, position, &bound)?;
            ready.source = source;
            let scale = ready.scales.get(dye).cloned().ok_or_else(|| {
                AppError::new("internal", "The viability dye has no axis to place a gate on.")
            })?;
            ready.scales = std::mem::take(&mut ready.scales).with(position, scale);
        }
        let mut again = steps[live..].to_vec();
        again[0].x = position;
        let mut samples: Vec<AutoSample<'_, CacheSource>> = group
            .iter_mut()
            .zip(&parents)
            .map(|(ready, parent)| AutoSample {
                scales: &ready.scales,
                source: &mut ready.source,
                parent: parent.as_ref(),
            })
            .collect();
        let gates = match auto_gate_kinds(&again, &mut samples, kinds, OWN_FIT_EVENTS) {
            Ok(gates) => gates,
            Err(GateError::AutoGate(_)) => return Ok(None),
            Err(other) => return Err(other.into()),
        };
        for (at, gates) in gates.into_iter().enumerate() {
            if let (Some(corrected), Some(marks)) = (&mut placed.samples[at], &marked[at]) {
                let kept = auto_members(&gates[0].gate, &mut samples[at])?;
                corrected.cells.kept = marks
                    .events
                    .iter()
                    .filter(|(event, _)| kept.contains(*event))
                    .count() as u64;
            }
            series[at].truncate(live);
            series[at].extend(gates);
        }
        for report in &mut placed.report {
            let mine = placed
                .samples
                .iter()
                .flatten()
                .filter(|sample| sample.name == report.parameter);
            for cells in mine.map(|sample| &sample.cells) {
                report.samples += usize::from(cells.cells > 0);
                report.cells += cells.cells;
                report.kept += cells.kept;
            }
        }
        Ok(Some(placed))
    }

    /// The samples of a group by their matrix, where the dye is a result of
    /// a spectral one. A square matrix leaves a dye no detectors of its own.
    fn sharing(&self, group: &[Ready], dye: ParameterId) -> Result<Vec<Sharing>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let mut found: Vec<(flowgo_analysis::MatrixId, Sharing)> = Vec::new();
        for (at, ready) in group.iter().enumerate() {
            let sample = &ready.sample;
            if !(sample.file_parameters()..sample.matrix_end()).contains(&dye) {
                continue;
            }
            let Some(id) = open.model.matrix_of(&sample.key) else {
                continue;
            };
            if let Some((_, shared)) = found.iter_mut().find(|(other, _)| *other == id) {
                shared.members.push(at);
                continue;
            }
            let Some(matrix) = open.model.matrix(id).filter(|matrix| matrix.spectral) else {
                continue;
            };
            let output = matrix
                .output_names()
                .iter()
                .position(|name| *name == sample.names[dye]);
            let detectors: Option<Vec<ParameterId>> = matrix
                .detectors()
                .iter()
                .map(|name| sample.position(name))
                .collect();
            let (Some(output), Some(detectors)) = (output, detectors) else {
                continue;
            };
            let tops = detectors.iter().map(|&detector| top(sample, detector)).collect();
            found.push((
                id,
                Sharing {
                    matrix: matrix.clone(),
                    dye: output,
                    members: vec![at],
                    detectors,
                    tops,
                },
            ));
        }
        Ok(found.into_iter().map(|(_, shared)| shared).collect())
    }

    /// The cells of each member that are off scale in a detector.
    fn marks(
        &self,
        shared: &Sharing,
        group: &[Ready],
        parents: &[Option<EventMask>],
    ) -> Result<Vec<Marks>, AppError> {
        // The largest area of each detector first: few heights need reading.
        let mut largest: Vec<Vec<f64>> = Vec::with_capacity(shared.members.len());
        for &member in &shared.members {
            let mut source = self.source(&group[member].sample, &shared.detectors)?;
            let mut most = vec![f64::NEG_INFINITY; shared.detectors.len()];
            each_block(&mut source, &shared.detectors, |_, columns| {
                for (most, column) in most.iter_mut().zip(columns) {
                    *most = column.iter().copied().fold(*most, f64::max);
                }
            })?;
            largest.push(most);
        }
        let floor = WORTH_A_LOOK * largest.iter().flatten().copied().fold(0.0, f64::max);
        let mut found = Vec::with_capacity(shared.members.len());
        for (&member, most) in shared.members.iter().zip(&largest) {
            let sample = &group[member].sample;
            let looked: Vec<(usize, ParameterId, f64)> = (0..shared.detectors.len())
                .filter(|&d| most[d] >= floor)
                .filter_map(|d| shared.tops[d].map(|(at, limit)| (d, at, limit)))
                .collect();
            let positions: Vec<ParameterId> = looked.iter().map(|(_, at, _)| *at).collect();
            let mut events: Vec<(usize, Vec<bool>)> = Vec::new();
            let mut source = self.source(sample, &positions)?;
            let count = usize::try_from(source.event_count()).unwrap_or(usize::MAX);
            let parent = parents[member].clone().unwrap_or_else(|| EventMask::full(count));
            each_block(&mut source, &positions, |first, columns| {
                for at in 0..columns.first().map_or(0, |column| column.len()) {
                    let off = |(column, (_, _, limit)): (&&[f64], &(usize, usize, f64))| column[at] >= *limit;
                    if parent.contains(first + at) && columns.iter().zip(&looked).any(off) {
                        let mut marks = vec![false; shared.detectors.len()];
                        for (column, (d, _, limit)) in columns.iter().zip(&looked) {
                            marks[*d] = column[at] >= *limit;
                        }
                        events.push((first + at, marks));
                    }
                }
            })?;
            found.push(Marks { parent, events });
        }
        Ok(found)
    }

    /// The cells to learn the reading from: those off scale, and cells on
    /// scale with little of the bright stains, whose dye and state are known
    /// from a live gate fitted without the others.
    fn learn(
        &self,
        shared: &Sharing,
        (dye, size): (ParameterId, ParameterId),
        stains: &[usize],
        step: &AutoStep,
        group: &mut [Ready],
        marks: &[Marks],
    ) -> Result<Option<Learned>, AppError> {
        // The live gate of the cells on scale alone.
        let mut on_scale: Vec<Option<EventMask>> = group.iter().map(|_| None).collect();
        for (&member, marks) in shared.members.iter().zip(marks) {
            let mut mask = EventMask::new(marks.parent.len());
            let mut off = marks.events.iter().map(|(event, _)| *event).peekable();
            for event in marks.parent.iter() {
                if off.next_if_eq(&event).is_none() {
                    mask.insert(event);
                }
            }
            on_scale[member] = Some(mask);
        }
        let mut samples: Vec<AutoSample<'_, CacheSource>> = group
            .iter_mut()
            .zip(&on_scale)
            .filter_map(|(ready, mask)| {
                Some(AutoSample {
                    scales: &ready.scales,
                    source: &mut ready.source,
                    parent: Some(mask.as_ref()?),
                })
            })
            .collect();
        let mut lines = Vec::new();
        let mut live = Vec::with_capacity(samples.len());
        let gates = match auto_gate_each(std::slice::from_ref(step), &mut samples, OWN_FIT_EVENTS) {
            Ok(gates) => gates,
            Err(GateError::AutoGate(_)) => return Ok(None),
            Err(other) => return Err(other.into()),
        };
        for (gates, sample) in gates.iter().zip(&mut samples) {
            lines.extend(gates[0].fit.line.map(|line| line.usual.unwrap_or(line.ratio)));
            live.push(auto_members(&gates[0].gate, sample)?);
        }
        lines.sort_unstable_by(f64::total_cmp);
        let line = lines.get(lines.len() / 2).copied().unwrap_or(0.0);

        let first = group[shared.members[0]].sample.file_parameters();
        let stains: Vec<ParameterId> = stains.iter().map(|stain| first + stain).collect();
        let columns: Vec<ParameterId> = shared
            .detectors
            .iter()
            .copied()
            .chain([size, dye])
            .chain(stains.iter().copied())
            .collect();
        let lights = shared.detectors.len();
        let every = |total: u64, most: usize| (total as usize).div_ceil(most).max(1);
        let on_total: u64 = on_scale.iter().flatten().map(EventMask::count).sum();
        let off_total: usize = marks.iter().map(|marks| marks.events.len()).sum();
        let (on_step, off_step) = (every(on_total, KNOWN_CELLS), every(off_total as u64, OFF_CELLS));
        let (mut on_seen, mut off_seen) = (0_usize, 0_usize);
        let mut learned = Learned {
            line,
            ..Learned::default()
        };
        let mut amounts: Vec<f64> = Vec::new();
        for ((&member, marks), live) in shared.members.iter().zip(marks).zip(&live) {
            let mut source = self.source(&group[member].sample, &columns)?;
            let mut off = marks.events.iter().peekable();
            each_block(&mut source, &columns, |first, columns| {
                for at in 0..columns.first().map_or(0, |column| column.len()) {
                    let event = first + at;
                    if !marks.parent.contains(event) {
                        continue;
                    }
                    let light = columns[..lights].iter().map(|column| column[at]);
                    if let Some((_, detectors)) = off.next_if(|(other, _)| *other == event) {
                        if off_seen % off_step == 0 {
                            learned.off.light.extend(light);
                            learned.off.size.push(columns[lights][at]);
                            learned.off_marks.push(detectors.clone());
                        }
                        off_seen += 1;
                    } else {
                        if on_seen % on_step == 0 {
                            learned.known.cells.light.extend(light);
                            learned.known.cells.size.push(columns[lights][at]);
                            learned.known.dye.push(columns[lights + 1][at]);
                            learned.known.live.push(live.contains(event));
                            amounts.push(columns[lights + 2..].iter().map(|column| column[at].abs()).sum());
                        }
                        on_seen += 1;
                    }
                }
            })?;
        }
        learned.known.keep_dimmest(lights, &amounts);
        Ok(Some(learned))
    }

    /// The derived parameter for a reading, and whether it is new: one of
    /// the workspace that does as well is used again.
    #[allow(clippy::too_many_arguments)]
    fn corrected_dye(
        &self,
        shared: &Sharing,
        mut corrects: Corrects,
        reading: Option<Reading>,
        (known, off): (&KnownCells, &Cells),
        line: f64,
        label: &str,
        new: &[DerivedRecord],
    ) -> Result<Option<(DerivedRecord, bool)>, AppError> {
        let detectors = shared.matrix.detectors();
        let stored = {
            let guard = self.lock();
            derived::stored(guard.as_ref().ok_or_else(AppError::no_workspace)?)?
        };
        let same_cells = |other: &Corrects| {
            other.dye == corrects.dye && other.limits == corrects.limits && other.size == corrects.size
        };
        for record in stored.values().chain(new) {
            let Some(other) = record.corrects.as_ref().filter(|other| same_cells(other)) else {
                continue;
            };
            let weights: Option<Vec<(usize, f64)>> = other
                .read_on
                .iter()
                .map(|(name, weight)| Some((detectors.iter().position(|d| d == name)?, *weight)))
                .collect();
            let as_good = match (&reading, weights) {
                (None, Some(weights)) => weights.is_empty(),
                (Some(reading), Some(weights)) if !weights.is_empty() => {
                    let own = |d: usize| reading.weights.iter().any(|(other, _)| *other == d);
                    let earlier = Reading {
                        weights,
                        per_size: other.per_size,
                        agreement: None,
                    };
                    let agrees = earlier.agreement_on(&shared.matrix, known, line);
                    earlier.weights.iter().all(|(d, _)| own(*d))
                        && agrees
                            .zip(reading.agreement)
                            .is_some_and(|(a, b)| a >= b - AS_GOOD)
                        && earlier.same_side(reading, &shared.matrix, off, line) >= TOLD_ALIKE
                }
                _ => false,
            };
            if as_good {
                return Ok(Some((record.clone(), false)));
            }
        }

        if let Some(reading) = reading {
            corrects.per_size = rounded(reading.per_size);
            corrects.read_on = reading
                .weights
                .iter()
                .map(|(d, weight)| (detectors[*d].clone(), rounded(*weight)))
                .collect();
        }
        let base = format!("{label}, off-scale cells corrected");
        let taken = |name: &str| stored.values().chain(new).any(|record| record.name == name);
        let Some(name) = std::iter::once(base.clone())
            .chain((2..=derived::MAX_DERIVED).map(|n| format!("{base} {n}")))
            .find(|name| !taken(name))
            .filter(|_| stored.len() + new.len() < derived::MAX_DERIVED)
        else {
            return Ok(None);
        };
        Ok(Some((
            DerivedRecord {
                v: 1,
                name,
                formula: formula_of(&corrects),
                min: 0.0,
                max: derived::DEFAULT_MAX,
                corrects: Some(corrects),
            },
            true,
        )))
    }
}

/// What a reading is learned from.
#[derive(Default)]
struct Learned {
    off: Cells,
    off_marks: Vec<Vec<bool>>,
    known: KnownCells,
    line: f64,
}

/// Where a detector shows that it is off scale: its height, or itself without
/// one, and the value from which on it is.
fn top(sample: &Sampled, detector: ParameterId) -> Option<(ParameterId, f64)> {
    let name = &sample.names[detector];
    let height = if name.ends_with("-H") {
        Some(detector)
    } else {
        name.strip_suffix("-A")
            .and_then(|stem| sample.position(&format!("{stem}-H")))
    };
    let at = height.unwrap_or(detector);
    let (_, range) = sample.described(at);
    let limit = if height.is_some() {
        range * TOP
    } else {
        range - 1.0
    };
    (range.is_finite() && range > 1.0).then(|| (at, (limit / sample.rescale).floor()))
}

/// Everywhere a detector shows that it is off scale. An area that ends at
/// the top of its own range is cut off there too, whatever its height.
pub(crate) fn tops(sample: &Sampled, detector: ParameterId) -> impl Iterator<Item = (ParameterId, f64)> {
    let first = top(sample, detector);
    let (_, range) = sample.described(detector);
    let itself = first
        .filter(|(at, _)| *at != detector && range.is_finite() && range > 1.0)
        .map(|_| (detector, ((range - 1.0) / sample.rescale).floor()));
    first.into_iter().chain(itself)
}

/// Reads parameters a block of events at a time: the first event of the
/// block, and its values, one slice per parameter.
pub(crate) fn each_block(
    source: &mut CacheSource,
    parameters: &[ParameterId],
    mut visit: impl FnMut(usize, &[&[f64]]),
) -> Result<(), AppError> {
    let events = usize::try_from(source.event_count()).unwrap_or(usize::MAX);
    let mut columns = vec![vec![0.0; CHUNK_EVENTS.min(events)]; parameters.len()];
    let mut first = 0;
    while first < events && !parameters.is_empty() {
        let len = CHUNK_EVENTS.min(events - first);
        for (column, parameter) in columns.iter_mut().zip(parameters) {
            source
                .read(*parameter, first as u64, &mut column[..len])
                .map_err(GateError::Source)?;
        }
        let views: Vec<&[f64]> = columns.iter().map(|column| &column[..len]).collect();
        visit(first, &views);
        first += len;
    }
    Ok(())
}

/// A coefficient to six digits, so that the formula can be read.
fn rounded(value: f64) -> f64 {
    format!("{value:.5e}").parse().unwrap_or(value)
}

/// The formula of a corrected dye: the unmixed dye, and past the limits the
/// reading. The step from one to the other is one unit of a height wide.
fn formula_of(corrects: &Corrects) -> String {
    let mut limits = corrects
        .limits
        .iter()
        .map(|(name, limit)| format!("[{name}] - {limit}"));
    let first = limits.next().unwrap_or_else(|| "0".to_owned());
    let over = limits.fold(first, |all, next| format!("max({all}, {next})"));
    let read = if corrects.read_on.is_empty() {
        UNREADABLE.to_owned()
    } else {
        let size = (&corrects.size, &corrects.per_size);
        let terms = corrects
            .read_on
            .iter()
            .map(|(name, weight)| (name, weight))
            .chain([size]);
        let mut text = String::new();
        for (name, weight) in terms.filter(|(_, weight)| **weight != 0.0) {
            let sign = match (text.is_empty(), *weight < 0.0) {
                (true, true) => "-",
                (true, false) => "",
                (false, true) => " - ",
                (false, false) => " + ",
            };
            text.push_str(&format!("{sign}{} * [{name}]", weight.abs()));
        }
        text
    };
    let dye = &corrects.dye;
    format!("[{dye}] + min(1, max(0, {over})) * ({read} - [{dye}])")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corrects(read_on: Vec<(String, f64)>) -> Corrects {
        Corrects {
            dye: "Comp-V5-A".into(),
            limits: vec![("B5-H".into(), 58_000.0), ("V9-H".into(), 57_000.0)],
            read_on,
            size: "SSC-A".into(),
            per_size: -0.002,
        }
    }

    fn value(corrects: &Corrects, height: f64) -> f64 {
        let names = ["Comp-V5-A", "B5-H", "V9-H", "V4-A", "V5-A", "SSC-A"].map(str::to_owned);
        let values = [-900_000.0, height, 10.0, 1_000.0, 2_000.0, 50_000.0];
        let formula = Formula::parse(&formula_of(corrects))
            .unwrap()
            .bind(&names)
            .unwrap();
        let inputs: Vec<f64> = formula.inputs().iter().map(|at| values[*at]).collect();
        formula.work(&inputs).value
    }

    #[test]
    fn the_formula_reads_the_dye_apart_only_off_scale() {
        let read = corrects(vec![("V4-A".into(), -0.5), ("V5-A".into(), 1.5)]);
        assert_eq!(value(&read, 57_999.0), -900_000.0);
        assert!((value(&read, 60_000.0) - 2_400.0).abs() < 1e-6);
        let unread = corrects(Vec::new());
        assert_eq!(value(&unread, 57_999.0), -900_000.0);
        assert!(value(&unread, 60_000.0) > 1e8);
    }
}
