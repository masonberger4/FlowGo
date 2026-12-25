//! Automatic autofluorescence removal.
//!
//! Cells glow on their own, without any stain. In a spectral cytometer that
//! glow (autofluorescence) reaches every detector, and unless it is taken
//! out it shows up in the unmixed stains: as a false signal, and as extra
//! spread around zero. The glow is not the same for every cell. Cell kinds
//! differ in its colour, and within one kind it changes with the size and
//! the state of the cell. One signature for all cells, fitted as one more
//! row of the matrix, therefore removes only part of it.
//!
//! This module finds out how many signatures the cells need and what they
//! are, with nothing to set by hand, and offers two ways to remove them.
//!
//! # Finding the signatures
//!
//! [`AfModel::discover`] looks at the raw detector values of unstained
//! cells, collected in [`UnstainedEvents`], and groups the cells by the
//! shape of their spectrum, whatever its brightness. Each group gives one
//! signature. A uniform sample gives one, and a mixed one gives several.
//!
//! # Removing them
//!
//! * **As rows of the matrix.** [`AfModel::add_rows_to`] adds the
//!   signatures to a matrix of stains, and [`AfModel::rows`] hands them to
//!   [`controls::build_spectral`](crate::controls::build_spectral). An
//!   ordinary [`Unmixer`](crate::Unmixer) then fits all of them to every
//!   event, so a cell whose glow lies anywhere between the signatures is
//!   covered. The result is a plain spectral matrix that FlowJo can apply
//!   as well. Use this unless there is a reason not to.
//! * **Cell by cell.** An [`AfUnmixer`] fits every event with the stains
//!   and with the signatures held at or above zero, either the best mix of
//!   them or the best single one ([`AfFit`]). This follows the per-cell
//!   autofluorescence matching of current spectral tools (the AutoSpectral
//!   method, bioRxiv 10.1101/2025.10.27.684855). Its results are the
//!   stains, the amount of autofluorescence ([`AF_OUTPUT`]) and the number
//!   of the leading signature ([`AF_INDEX_OUTPUT`]), stored in the event
//!   cache like the outputs of an `Unmixer`. Every row of a matrix adds
//!   spread to the other rows, so this is the way to go when a panel has
//!   too many stains to spare rows for autofluorescence. FlowJo has nothing
//!   like it, so these numbers cannot be had from FlowJo.
//!
//! # What was measured
//!
//! On plates recorded on a BD FACSDiscover A8 (44 detectors, two stains),
//! with the signatures found on the unstained wells of one plate and
//! tested on wells of other plates that did not carry the stain looked at,
//! `examples/af_check.rs` gave four signatures. As rows, they brought the
//! spread of that stain's result around zero down to about a quarter of
//! what it is without autofluorescence removal, and to less than a third
//! of what one median signature as a row leaves. What the fit left of the
//! raw values fell to between an eighth and a half. Cell by cell, the
//! spread fell less, to between 40% and 60%, because the glow of those
//! cells is a mix that reaches beyond the signatures. The numbers depend
//! on the cells and the panel, so measure again before relying on them
//! elsewhere.

use flowgo_cache::{CacheError, Column, ColumnKey, EventCache, SourceId, ValueType};
use flowgo_fcs::{FcsFile, ReadAt};
use sha2::{Digest, Sha256};

use crate::controls::Autofluorescence;
use crate::error::CompError;
use crate::linalg;
use crate::mask::EventMask;
use crate::matrix::{Output, SpilloverMatrix};

/// The name of the output that holds the amount of autofluorescence of
/// each event, in the units of the brightest detector of its signature.
pub const AF_OUTPUT: &str = "Autofluorescence";

/// The name of the output that says which signature was used for each
/// event: 1 for the first signature of the model, and 0 when none was.
pub const AF_INDEX_OUTPUT: &str = "AF Index";

/// Bytes of the FCS file read per step, as in the cache's own builds.
const BLOCK_BYTES: usize = 1 << 20;

/// Starts every key hash. Change it when the way the outputs are computed
/// changes in a way the hashed numbers do not show.
const KEY_DOMAIN: &[u8] = b"flowgo-comp per-cell autofluorescence v1";

/// Steps of the search for the direction along which a group is split.
const POWER_STEPS: usize = 30;

/// A signature that lies this close to the span of the stains, as a share
/// of its own length squared, cannot be told apart from them.
const MIN_INDEPENDENCE: f64 = 1e-9;

/// The raw detector values of unstained cells, from one sample or several.
///
/// Add every unstained sample whose cells should be covered: one per cell
/// kind, tissue or treatment. At most a fixed number of events is kept per
/// sample ([`UnstainedEvents::DEFAULT_LIMIT`] unless changed), taken at
/// even steps through the sample, so a large file costs no more memory than
/// a small one. Events with a value that is not a number are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct UnstainedEvents {
    detectors: Vec<String>,
    /// One row of `detectors.len()` values per event.
    rows: Vec<f64>,
    limit: usize,
}

impl UnstainedEvents {
    /// How many events are kept per sample unless
    /// [`UnstainedEvents::with_limit`] says otherwise.
    pub const DEFAULT_LIMIT: usize = 20_000;

    /// An empty collection for the detectors named `detectors`, which are
    /// the fluorescence detectors the unmixing uses, in any order.
    pub fn new(detectors: &[String]) -> Result<UnstainedEvents, CompError> {
        if detectors.is_empty() {
            return Err(CompError::Invalid("no detectors were named".into()));
        }
        if let Some(twice) = detectors
            .iter()
            .enumerate()
            .find(|(at, name)| detectors[..*at].contains(name))
        {
            return Err(CompError::Invalid(format!(
                "detector {:?} is named twice",
                twice.1
            )));
        }
        Ok(UnstainedEvents {
            detectors: detectors.to_vec(),
            rows: Vec::new(),
            limit: Self::DEFAULT_LIMIT,
        })
    }

    /// Keeps at most `events` events of each sample added from here on.
    #[must_use]
    pub fn with_limit(mut self, events: usize) -> UnstainedEvents {
        self.limit = events.max(1);
        self
    }

    /// The detectors, in the order of the values of an event.
    pub fn detectors(&self) -> &[String] {
        &self.detectors
    }

    /// The number of events held.
    pub fn len(&self) -> usize {
        self.rows.len() / self.detectors.len()
    }

    /// Whether no events are held.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The values of event `at`, one per detector.
    pub fn event(&self, at: usize) -> Option<&[f64]> {
        let m = self.detectors.len();
        self.rows
            .get(at.checked_mul(m)?..at.checked_mul(m)?.checked_add(m)?)
    }

    /// Adds a sample held in memory. `raw[j]` holds the values of detector
    /// `j` for every event. Returns the number of events kept.
    pub fn push(&mut self, raw: &[&[f64]]) -> Result<usize, CompError> {
        let m = self.detectors.len();
        if raw.len() != m {
            return Err(CompError::Invalid(format!(
                "{} columns given for {m} detectors",
                raw.len()
            )));
        }
        let events = raw.first().map_or(0, |c| c.len());
        if raw.iter().any(|c| c.len() != events) {
            return Err(CompError::Invalid("the columns differ in length".into()));
        }
        let before = self.len();
        for event in 0..events {
            if kept(event as u64, events as u64, self.limit as u64)
                && raw.iter().all(|c| c[event].is_finite())
            {
                self.rows.extend(raw.iter().map(|c| c[event]));
            }
        }
        Ok(self.len() - before)
    }

    /// Adds the events of `file` that `mask` selects, or all of them
    /// without a mask, read straight from the file. A mask of the cells
    /// (scatter gate, single cells, nothing saturated) gives cleaner
    /// signatures than the whole file. Returns the number of events kept.
    ///
    /// About 1 MiB of the file is in memory at a time.
    pub fn push_file<S: ReadAt>(
        &mut self,
        file: &FcsFile<S>,
        mask: Option<&EventMask>,
    ) -> Result<usize, CompError> {
        let inputs = locate(&self.detectors, file)?;
        let events = file.event_count();
        if let Some(mask) = mask {
            if mask.len() != events {
                return Err(CompError::Invalid(format!(
                    "a selection over {} events was used on a file of {events}",
                    mask.len()
                )));
            }
        }
        let total = mask.map_or(events, EventMask::count);
        let block_events = (BLOCK_BYTES / file.layout().event_bytes().max(1)).max(1);
        let mut columns: Vec<Vec<f64>> = vec![Vec::new(); inputs.len()];
        let mut reader = file.events_in(0..events, block_events)?;
        let before = self.len();
        let (mut first, mut rank) = (0u64, 0u64);
        while let Some(block) = reader.next_block()? {
            for (column, input) in columns.iter_mut().zip(&inputs) {
                column.clear();
                block.column(*input, column)?;
            }
            for event in 0..block.len() {
                if mask.is_some_and(|m| !m.contains(first + event as u64)) {
                    continue;
                }
                if kept(rank, total, self.limit as u64) && columns.iter().all(|c| c[event].is_finite()) {
                    self.rows.extend(columns.iter().map(|c| c[event]));
                }
                rank += 1;
            }
            first += block.len() as u64;
        }
        Ok(self.len() - before)
    }
}

/// Whether the event of rank `rank` among `total` is kept when at most
/// `limit` are: all of them when they fit, otherwise `limit` of them at
/// even steps.
fn kept(rank: u64, total: u64, limit: u64) -> bool {
    if total <= limit {
        return true;
    }
    let (rank, total, limit) = (u128::from(rank), u128::from(total), u128::from(limit));
    (rank + 1) * limit / total > rank * limit / total
}

/// The position among the file's parameters of each of `detectors`, matched
/// by exact name, the first parameter with a name winning.
fn locate<S: ReadAt>(detectors: &[String], file: &FcsFile<S>) -> Result<Vec<usize>, CompError> {
    detectors
        .iter()
        .map(|detector| {
            file.parameters()
                .iter()
                .position(|p| p.name == *detector)
                .ok_or_else(|| CompError::Mismatch(format!("the file has no detector {detector:?}")))
        })
        .collect()
}

/// Choices in finding signatures. The defaults were set on unstained wells
/// measured on a BD FACSDiscover A8.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AfOptions {
    /// The largest number of signatures. 1 gives the one signature of all
    /// cells together. Default 8.
    pub max_signatures: usize,
    /// Two groups of cells keep a signature each only when that removes at
    /// least this share of what one signature for both would leave
    /// unexplained. Default 0.25.
    pub min_gain: f64,
    /// The fewest cells a signature may stand for. Default 50.
    pub min_events: usize,
    /// The most rounds of regrouping after each split. Default 100.
    pub max_iterations: usize,
}

impl Default for AfOptions {
    fn default() -> Self {
        AfOptions {
            max_signatures: 8,
            min_gain: 0.25,
            min_events: 50,
            max_iterations: 100,
        }
    }
}

/// The spectrum of one kind of autofluorescence.
#[derive(Clone, Debug, PartialEq)]
pub struct AfSignature {
    /// Its name, such as "AF 1".
    pub label: String,
    /// Its share in every detector, with the brightest detector at 1 and
    /// nothing below 0.
    pub signal: Vec<f64>,
    /// The number of unstained events it was found from.
    pub events: u64,
    /// The median amount of it in those events, in the units of its
    /// brightest detector.
    pub brightness: f64,
}

/// The autofluorescence signatures of a set of unstained cells.
#[derive(Clone, Debug, PartialEq)]
pub struct AfModel {
    detectors: Vec<String>,
    signatures: Vec<AfSignature>,
    explained: Option<f64>,
}

impl AfModel {
    /// Finds the signatures of `events`.
    ///
    /// Only the direction of an event in detector space counts, not its
    /// length, so dim and bright cells of one kind end up together. Events
    /// count in proportion to their brightness up to the median brightness
    /// and equally above it, so neither the noise of dim events nor a few
    /// very bright ones steer the result.
    ///
    /// The search starts with one signature, the direction of the sum of
    /// all events. It then repeatedly takes the group whose split in two
    /// gains the most, splits it along the direction in which its events
    /// differ most, and regroups all events around the new signatures, up
    /// to the largest number allowed. After that it merges groups back, the
    /// pair that loses the least first, for as long as a merge loses little
    /// (see [`AfOptions::min_gain`]). Splitting first and merging after
    /// finds kinds that a search stopping at the first weak split misses.
    /// The same events always give the same signatures.
    ///
    /// The search takes time in proportion to the events. Of more than 60,000
    /// it is made on that many at even steps, and all events are then grouped
    /// around what it found.
    ///
    /// The signatures come out with the most common first, named "AF 1",
    /// "AF 2" and so on.
    pub fn discover(events: &UnstainedEvents, options: &AfOptions) -> Result<AfModel, CompError> {
        let m = events.detectors.len();
        // Events without any signal have no direction.
        let lit: Vec<usize> = (0..events.len())
            .filter(|i| events.rows[i * m..(i + 1) * m].iter().any(|v| *v != 0.0))
            .collect();
        if lit.is_empty() {
            return Err(CompError::Invalid(
                "there are no unstained events to find autofluorescence in".into(),
            ));
        }
        // The events with those brighter than the median scaled down to it.
        let mut lengths: Vec<f64> = lit
            .iter()
            .map(|i| norm(&events.rows[i * m..(i + 1) * m]))
            .collect();
        let cap = crate::controls::median(&mut lengths.clone()).unwrap_or(0.0);
        let mut scaled = Vec::with_capacity(lit.len() * m);
        for (i, length) in lit.iter().zip(&mut lengths) {
            let factor = if *length > cap { cap / *length } else { 1.0 };
            scaled.extend(events.rows[i * m..(i + 1) * m].iter().map(|v| v * factor));
            *length *= factor;
        }
        let total: f64 = lengths.iter().sum();
        let cloud = Cloud { m, rows: &scaled };
        let all: Vec<usize> = (0..lit.len()).collect();
        let none = || CompError::Invalid("the unstained events have no signal on balance".into());
        let (centroids, labels) = if all.len() <= SEARCHED {
            cloud.kinds(&all, &lengths, options).ok_or_else(none)?
        } else {
            // The search takes evenly spaced events, so every sample has its
            // part; the signatures are then set by all of them.
            let some: Vec<usize> = (0..all.len())
                .filter(|i| kept(*i as u64, all.len() as u64, SEARCHED as u64))
                .collect();
            let (mut centroids, _) = cloud.kinds(&some, &lengths, options).ok_or_else(none)?;
            let mut labels = vec![0usize; all.len()];
            cloud.regroup(&all, &mut centroids, &mut labels, options.max_iterations);
            (centroids, labels)
        };

        let unexplained = cloud.unexplained(&all, &centroids, &labels);
        let mut found = Vec::new();
        for (k, centroid) in centroids.iter().enumerate() {
            let Some(signal) = peak_scaled(centroid) else {
                continue;
            };
            let own = dot(&signal, &signal);
            let mut amounts: Vec<f64> = (0..all.len())
                .filter(|i| labels[*i] == k)
                .map(|i| dot(&events.rows[lit[i] * m..(lit[i] + 1) * m], &signal) / own)
                .collect();
            if amounts.is_empty() {
                continue;
            }
            let events = amounts.len() as u64;
            let brightness = crate::controls::median(&mut amounts).unwrap_or(0.0);
            found.push(AfSignature {
                label: String::new(),
                signal,
                events,
                brightness,
            });
        }
        if found.is_empty() {
            return Err(CompError::Invalid(
                "the unstained events are not above zero in any detector".into(),
            ));
        }
        found.sort_by_key(|signature| std::cmp::Reverse(signature.events));
        for (at, signature) in found.iter_mut().enumerate() {
            signature.label = format!("AF {}", at + 1);
        }
        Ok(AfModel {
            detectors: events.detectors.clone(),
            signatures: found,
            explained: (total > 0.0).then(|| 1.0 - unexplained / total),
        })
    }

    /// A model of signatures that are known already, such as saved ones.
    /// Each is scaled so that its brightest detector is 1, and values below
    /// zero become zero.
    pub fn from_signatures(detectors: &[String], signatures: Vec<AfSignature>) -> Result<AfModel, CompError> {
        if signatures.is_empty() {
            return Err(CompError::Invalid("a model needs a signature".into()));
        }
        let mut scaled = Vec::with_capacity(signatures.len());
        for mut signature in signatures {
            if signature.signal.len() != detectors.len() || signature.signal.iter().any(|v| !v.is_finite()) {
                return Err(CompError::Invalid(format!(
                    "autofluorescence {:?} does not have one value per detector",
                    signature.label
                )));
            }
            signature.signal = peak_scaled(&signature.signal).ok_or_else(|| {
                CompError::Invalid(format!("autofluorescence {:?} has no signal", signature.label))
            })?;
            scaled.push(signature);
        }
        Ok(AfModel {
            detectors: detectors.to_vec(),
            signatures: scaled,
            explained: None,
        })
    }

    /// The detectors, in the order of the values of a signature.
    pub fn detectors(&self) -> &[String] {
        &self.detectors
    }

    /// The signatures, the most common first.
    pub fn signatures(&self) -> &[AfSignature] {
        &self.signatures
    }

    /// How much of the unstained events the signatures describe, from 0 to
    /// 1: the mean, weighted as in [`AfModel::discover`], of the cosine
    /// between an event and its signature. `None` for a model that was not found from
    /// events.
    pub fn explained(&self) -> Option<f64> {
        self.explained
    }

    /// The signatures as rows for
    /// [`controls::build_spectral`](crate::controls::build_spectral), which
    /// fits all of them to every event instead of one per event.
    pub fn rows(&self) -> Vec<Autofluorescence> {
        self.signatures
            .iter()
            .map(|signature| Autofluorescence {
                label: signature.label.clone(),
                signal: signature.signal.clone(),
            })
            .collect()
    }

    /// `matrix` with one more row for each signature, for a matrix that
    /// holds stains only, such as one read from a FlowJo workspace.
    ///
    /// An [`Unmixer`](crate::Unmixer) made from the result fits every
    /// signature to every event and so takes the autofluorescence out of
    /// the stains. The result is an ordinary spectral matrix, which FlowJo
    /// can apply too. FlowJo names every output after a detector, so each
    /// signature is named after its brightest detector that no other output
    /// has taken, and carries its own name as the label. The name, prefix,
    /// suffix, attributes and weights of `matrix` are kept.
    pub fn add_rows_to(&self, matrix: &SpilloverMatrix) -> Result<SpilloverMatrix, CompError> {
        let detectors = matrix.detectors();
        let from_model = self.positions(matrix)?;
        let mut taken: Vec<bool> = detectors
            .iter()
            .map(|detector| matrix.outputs().iter().any(|output| output.detector == *detector))
            .collect();
        let mut outputs = matrix.outputs().to_vec();
        let mut values = matrix.values().to_vec();
        for signature in &self.signatures {
            let picked: Vec<f64> = from_model.iter().map(|j| signature.signal[*j]).collect();
            let row = peak_scaled(&picked).ok_or_else(|| {
                CompError::Invalid(format!(
                    "autofluorescence {:?} has no signal in the detectors of matrix {:?}",
                    signature.label, matrix.name
                ))
            })?;
            let free = (0..detectors.len())
                .filter(|j| !taken[*j])
                .max_by(|x, y| row[*x].total_cmp(&row[*y]))
                .ok_or_else(|| CompError::Invalid("there are more signals than detectors".into()))?;
            outputs.push(Output::labelled(detectors[free].clone(), signature.label.clone()));
            taken[free] = true;
            values.extend(row);
        }
        let mut extended =
            SpilloverMatrix::spectral(matrix.name.clone(), outputs, detectors.to_vec(), values)?;
        extended.prefix.clone_from(&matrix.prefix);
        extended.suffix.clone_from(&matrix.suffix);
        extended.attributes.clone_from(&matrix.attributes);
        extended.set_weights(matrix.weights().map(<[f64]>::to_vec))?;
        Ok(extended)
    }

    /// Where each detector of `matrix` is among the model's detectors.
    fn positions(&self, matrix: &SpilloverMatrix) -> Result<Vec<usize>, CompError> {
        matrix
            .detectors()
            .iter()
            .map(|detector| {
                self.detectors.iter().position(|d| d == detector).ok_or_else(|| {
                    CompError::Mismatch(format!(
                        "the autofluorescence signatures do not cover detector {detector:?} of matrix {:?}",
                        matrix.name
                    ))
                })
            })
            .collect()
    }
}

/// `values` with everything below zero at zero and the largest at 1, or
/// `None` when nothing is above zero.
fn peak_scaled(values: &[f64]) -> Option<Vec<f64>> {
    let peak = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (peak > 0.0 && peak.is_finite()).then(|| values.iter().map(|v| (v / peak).max(0.0)).collect())
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn norm(a: &[f64]) -> f64 {
    dot(a, a).sqrt()
}

/// Scales `v` to length 1. False, with `v` untouched, when it has no
/// length.
fn make_unit(v: &mut [f64]) -> bool {
    let length = norm(v);
    if length > 0.0 && length.is_finite() {
        v.iter_mut().for_each(|x| *x /= length);
        true
    } else {
        false
    }
}

/// A group cut in two.
struct Split {
    first: Vec<f64>,
    second: Vec<f64>,
    /// How much better the two directions describe the group than its one.
    gain: f64,
}

/// Events as points in detector space, grouped by direction.
///
/// A set of unit directions describes the events by `sum of event . its
/// direction`, each event having the direction it is closest to. That sum
/// is at most the sum of the lengths of the events, and the difference is
/// what the directions leave unexplained.
struct Cloud<'a> {
    m: usize,
    rows: &'a [f64],
}

/// The most events in which the kinds of cells are looked for. Of more, this
/// many at even steps are searched, and all of them set the result.
const SEARCHED: usize = 60_000;

/// How many events are given to directions at a time. Fewer are not worth
/// more than one thread.
const SHARE: usize = 5_000;

impl Cloud<'_> {
    fn row(&self, event: usize) -> &[f64] {
        &self.rows[event * self.m..(event + 1) * self.m]
    }

    /// The unit direction of the sum of `members`.
    fn direction(&self, members: &[usize]) -> Option<Vec<f64>> {
        let mut sum = vec![0.0; self.m];
        for i in members {
            sum.iter_mut().zip(self.row(*i)).for_each(|(s, v)| *s += v);
        }
        make_unit(&mut sum).then_some(sum)
    }

    /// Gives every member the direction it is closest to and moves each
    /// direction to the sum of its members, until nothing changes.
    /// `labels[at]` is the direction of `members[at]`.
    fn regroup(&self, members: &[usize], centroids: &mut [Vec<f64>], labels: &mut [usize], rounds: usize) {
        for round in 0..rounds.max(1) {
            let (changed, mut sums) = self.nearest(members, centroids, labels);
            if round > 0 && changed == 0 {
                break;
            }
            for (centroid, sum) in centroids.iter_mut().zip(&mut sums) {
                // A direction that lost all its members stays where it was.
                if make_unit(sum) {
                    centroid.copy_from_slice(sum);
                }
            }
        }
    }

    /// Gives every member the direction it is closest to. Returns how many
    /// changed, and the sum of each direction's members.
    ///
    /// The members are summed in parts of a fixed size, which are shared out
    /// among the processors, so the answer does not depend on how many
    /// there are.
    fn nearest(
        &self,
        members: &[usize],
        centroids: &[Vec<f64>],
        labels: &mut [usize],
    ) -> (usize, Vec<Vec<f64>>) {
        let work = |(labels, members): (&mut [usize], &[usize])| {
            let mut changed = 0usize;
            let mut sums = vec![vec![0.0; self.m]; centroids.len()];
            for (label, i) in labels.iter_mut().zip(members) {
                let row = self.row(*i);
                let mut best = (0, f64::NEG_INFINITY);
                for (k, centroid) in centroids.iter().enumerate() {
                    let along = dot(row, centroid);
                    if along > best.1 {
                        best = (k, along);
                    }
                }
                if *label != best.0 {
                    *label = best.0;
                    changed += 1;
                }
                sums[best.0].iter_mut().zip(row).for_each(|(s, v)| *s += v);
            }
            (changed, sums)
        };
        let parts: Vec<_> = labels.chunks_mut(SHARE).zip(members.chunks(SHARE)).collect();
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(parts.len());
        let done: Vec<_> = if threads < 2 {
            parts.into_iter().map(work).collect()
        } else {
            let each = parts.len().div_ceil(threads);
            let mut shares: Vec<Vec<_>> = Vec::with_capacity(threads);
            let mut parts = parts.into_iter().peekable();
            while parts.peek().is_some() {
                shares.push(parts.by_ref().take(each).collect());
            }
            std::thread::scope(|scope| {
                let work = &work;
                let threads: Vec<_> = shares
                    .into_iter()
                    .map(|share| scope.spawn(move || share.into_iter().map(work).collect::<Vec<_>>()))
                    .collect();
                threads
                    .into_iter()
                    .flat_map(|thread| {
                        thread
                            .join()
                            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                    })
                    .collect()
            })
        };
        let mut changed = 0;
        let mut sums = vec![vec![0.0; self.m]; centroids.len()];
        for (more, part) in done {
            changed += more;
            for (sum, part) in sums.iter_mut().zip(part) {
                sum.iter_mut().zip(part).for_each(|(s, v)| *s += v);
            }
        }
        (changed, sums)
    }

    /// What the directions leave unexplained of `members`.
    fn unexplained(&self, members: &[usize], centroids: &[Vec<f64>], labels: &[usize]) -> f64 {
        members
            .iter()
            .zip(labels)
            .map(|(i, label)| {
                let row = self.row(*i);
                norm(row) - dot(row, &centroids[*label])
            })
            .sum()
    }

    /// The kinds of cells among `members`: a direction for each, and the
    /// kind of every member. `lengths` holds the length of every row. `None`
    /// when the members have no signal on balance.
    fn kinds(
        &self,
        members: &[usize],
        lengths: &[f64],
        options: &AfOptions,
    ) -> Option<(Vec<Vec<f64>>, Vec<usize>)> {
        let m = self.m;
        let total: f64 = members.iter().map(|i| lengths[*i]).sum();
        let first = self.direction(members)?;
        let min_events = options.min_events.max(1);
        let mut centroids = vec![first];
        let mut labels = vec![0usize; members.len()];

        // Split.
        loop {
            self.regroup(members, &mut centroids, &mut labels, options.max_iterations);
            if centroids.len() >= options.max_signatures.max(1) {
                break;
            }
            let mut best: Option<(usize, Split)> = None;
            for (k, split) in self
                .splits(members, &centroids, &labels, options)
                .into_iter()
                .enumerate()
            {
                let Some(split) = split else {
                    continue;
                };
                if best.as_ref().is_none_or(|(_, b)| split.gain > b.gain) {
                    best = Some((k, split));
                }
            }
            match best {
                Some((k, split)) if split.gain > 0.0 => {
                    centroids[k] = split.first;
                    centroids.push(split.second);
                }
                _ => break,
            }
        }

        // Merge back. A group's direction is the direction of the sum of
        // its members, and it explains the length of that sum. So merging
        // two groups loses the two lengths less the length of the two sums
        // added up. A group that regrouping left too small is merged
        // whatever it loses.
        while centroids.len() > 1 {
            let k = centroids.len();
            let mut sums = vec![vec![0.0; m]; k];
            let mut counts = vec![0usize; k];
            for (i, label) in members.iter().zip(&labels) {
                sums[*label]
                    .iter_mut()
                    .zip(self.row(*i))
                    .for_each(|(s, v)| *s += v);
                counts[*label] += 1;
            }
            let unexplained = total - sums.iter().map(|sum| norm(sum)).sum::<f64>();
            let mut least: Option<(usize, usize, f64)> = None;
            let mut small: Option<(usize, usize, f64)> = None;
            for a in 0..k {
                for b in a + 1..k {
                    let joined: Vec<f64> = sums[a].iter().zip(&sums[b]).map(|(x, y)| x + y).collect();
                    let loss = norm(&sums[a]) + norm(&sums[b]) - norm(&joined);
                    if least.is_none_or(|(_, _, best)| loss < best) {
                        least = Some((a, b, loss));
                    }
                    if (counts[a] < min_events || counts[b] < min_events)
                        && small.is_none_or(|(_, _, best)| loss < best)
                    {
                        small = Some((a, b, loss));
                    }
                }
            }
            let merge = match (small, least) {
                (Some((a, b, _)), _) => Some((a, b)),
                (None, Some((a, b, loss))) if loss < options.min_gain * (unexplained + loss) => Some((a, b)),
                _ => None,
            };
            let Some((a, b)) = merge else {
                break;
            };
            let joined: Vec<f64> = sums[a].iter().zip(&sums[b]).map(|(x, y)| x + y).collect();
            centroids[a] = joined;
            if !make_unit(&mut centroids[a]) {
                break;
            }
            centroids.remove(b);
            for label in &mut labels {
                if *label == b {
                    *label = a;
                } else if *label > b {
                    *label -= 1;
                }
            }
            self.regroup(members, &mut centroids, &mut labels, options.max_iterations);
        }
        Some((centroids, labels))
    }

    /// The best cut of each group of `members`, all looked for at once.
    fn splits(
        &self,
        members: &[usize],
        centroids: &[Vec<f64>],
        labels: &[usize],
        options: &AfOptions,
    ) -> Vec<Option<Split>> {
        let one = |k: usize| {
            let group: Vec<usize> = members
                .iter()
                .zip(labels)
                .filter(|(_, label)| **label == k)
                .map(|(i, _)| *i)
                .collect();
            self.split(
                &group,
                &centroids[k],
                options.min_events.max(1),
                options.max_iterations,
            )
        };
        if members.len() < SHARE {
            return (0..centroids.len()).map(one).collect();
        }
        std::thread::scope(|scope| {
            let one = &one;
            let parts: Vec<_> = (0..centroids.len())
                .map(|k| scope.spawn(move || one(k)))
                .collect();
            parts
                .into_iter()
                .map(|part| {
                    part.join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
                .collect()
        })
    }

    /// The best cut of `members`, which share the direction `centroid`,
    /// into two groups of at least `min_events`.
    fn split(&self, members: &[usize], centroid: &[f64], min_events: usize, rounds: usize) -> Option<Split> {
        if members.len() < 2 * min_events {
            return None;
        }
        let m = self.m;
        // The direction, at right angles to the centroid, in which the
        // members differ most. Each member counts in proportion to its
        // length. It is found by repeated multiplication, starting from the
        // detector that differs most.
        let mut spread = vec![0.0; m];
        for i in members {
            let row = self.row(*i);
            let length = norm(row);
            let along = dot(row, centroid);
            for j in 0..m {
                let off = row[j] - along * centroid[j];
                spread[j] += off * off / length;
            }
        }
        let start = (0..m).max_by(|x, y| spread[*x].total_cmp(&spread[*y]))?;
        let mut axis = vec![0.0; m];
        axis[start] = 1.0;
        let mut next = vec![0.0; m];
        for _ in 0..POWER_STEPS {
            let across = dot(&axis, centroid);
            axis.iter_mut().zip(centroid).for_each(|(a, c)| *a -= across * c);
            if !make_unit(&mut axis) {
                return None;
            }
            next.fill(0.0);
            for i in members {
                let row = self.row(*i);
                let weight = dot(row, &axis) / norm(row);
                next.iter_mut().zip(row).for_each(|(n, v)| *n += weight * v);
            }
            std::mem::swap(&mut axis, &mut next);
        }
        let across = dot(&axis, centroid);
        axis.iter_mut().zip(centroid).for_each(|(a, c)| *a -= across * c);
        if !make_unit(&mut axis) {
            return None;
        }

        let mut labels: Vec<usize> = members
            .iter()
            .map(|i| usize::from(dot(self.row(*i), &axis) > 0.0))
            .collect();
        let side = |which: usize, labels: &[usize]| -> Vec<usize> {
            members
                .iter()
                .zip(labels)
                .filter(|(_, label)| **label == which)
                .map(|(i, _)| *i)
                .collect()
        };
        let mut centroids = vec![
            self.direction(&side(0, &labels))?,
            self.direction(&side(1, &labels))?,
        ];
        self.regroup(members, &mut centroids, &mut labels, rounds);
        let second = labels.iter().filter(|label| **label == 1).count();
        if second < min_events || members.len() - second < min_events {
            return None;
        }
        let before: f64 = members.iter().map(|i| dot(self.row(*i), centroid)).sum();
        let after: f64 = members
            .iter()
            .zip(&labels)
            .map(|(i, label)| dot(self.row(*i), &centroids[*label]))
            .sum();
        let second = centroids.pop()?;
        let first = centroids.pop()?;
        Some(Split {
            first,
            second,
            gain: after - before,
        })
    }
}

/// How the signatures of a model are fitted to an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AfFit {
    /// The mix of signatures that fits the event best, with no signature
    /// counted below zero. A cell whose glow lies between two signatures
    /// gets some of each, and most cells use only a few.
    #[default]
    Mix,
    /// The one signature that fits the event best. It adds the least
    /// spread to the stains, and suits samples in which every cell has the
    /// glow of one kind.
    One,
}

/// A spectral matrix and an [`AfModel`] made ready for one file layout.
///
/// Every event is fitted by least squares with the stains of the matrix,
/// which may come out below zero as in any unmixing, and with the
/// signatures of the model, which may not: a cell cannot glow less than
/// not at all. That limit is what keeps many signatures from adding the
/// spread that as many rows of a matrix would. [`AfFit`] says whether an
/// event may use several signatures or one.
///
/// The outputs are the outputs of the matrix under their own names, then
/// [`AF_OUTPUT`], the summed amount of the signatures, and
/// [`AF_INDEX_OUTPUT`], the number of the signature with the largest
/// amount, or 0 for an event that no signature fits with an amount above
/// zero. Such an event is unmixed with the stains alone.
///
/// The fit is not solved from scratch for every event. The fit of the
/// stains alone is one weighted sum per stain. What a signature adds to
/// that fit depends only on the part of it that the stains cannot
/// reproduce, so one more weighted sum per signature, together with
/// constants worked out once, gives the amounts, and each amount changes
/// each stain by a constant.
#[derive(Clone, Debug, PartialEq)]
pub struct AfUnmixer {
    outputs: Vec<String>,
    inputs: Vec<usize>,
    stains: usize,
    labels: Vec<String>,
    fit: AfFit,
    /// `stains + labels.len()` rows of `inputs.len()` coefficients: the fit
    /// of each stain without autofluorescence, then, per signature, the
    /// part of it that the stains cannot reproduce.
    linear: Vec<f64>,
    /// `labels.len()` rows of `stains` values: what one unit of a signature
    /// takes out of each stain.
    shifts: Vec<f64>,
    /// `labels.len()` rows of as many values: the products of those parts
    /// of the signatures with each other.
    gram: Vec<f64>,
    notes: Vec<String>,
}

impl AfUnmixer {
    /// Prepares `matrix` and `model` for a file whose parameters are called
    /// `parameters`, in file order.
    ///
    /// `matrix` holds the stains only, without a row for autofluorescence,
    /// and needs more detectors than rows. The file must have all of its
    /// detectors and `model` must cover all of them, matched by exact name.
    /// Detector weights of the matrix are used as in an
    /// [`Unmixer`](crate::Unmixer). A signature that the stains can
    /// reproduce exactly is left out, and [`AfUnmixer::notes`] says so.
    pub fn new(
        matrix: &SpilloverMatrix,
        model: &AfModel,
        parameters: &[&str],
    ) -> Result<AfUnmixer, CompError> {
        let detectors = matrix.detectors();
        let (n, m) = (matrix.outputs().len(), detectors.len());
        if m <= n {
            return Err(CompError::Mismatch(format!(
                "matrix {:?} has {m} detectors for {n} outputs, which leaves none to see autofluorescence with",
                matrix.name
            )));
        }
        let from_model = model.positions(matrix)?;
        let inputs = detectors
            .iter()
            .map(|detector| {
                parameters
                    .iter()
                    .position(|p| *p == detector.as_str())
                    .ok_or_else(|| {
                        CompError::Mismatch(format!(
                            "the file lacks detector {detector:?} of matrix {:?}",
                            matrix.name
                        ))
                    })
            })
            .collect::<Result<Vec<usize>, CompError>>()?;

        // As in `Unmixer::new`: raw = transpose(S) * amounts, with both
        // sides scaled by the square roots of the weights.
        let root_weights: Vec<f64> = match matrix.weights() {
            Some(weights) => weights.iter().map(|w| w.sqrt()).collect(),
            None => vec![1.0; m],
        };
        let mut design = vec![0.0; m * n];
        for j in 0..m {
            for i in 0..n {
                design[j * n + i] = matrix.values()[i * m + j] * root_weights[j];
            }
        }
        let solved = linalg::pseudo_inverse(m, n, &design).ok_or_else(|| {
            CompError::Singular(format!(
                "two outputs of matrix {:?} have the same signature, or one has none",
                matrix.name
            ))
        })?;

        let mut linear = vec![0.0; n * m];
        for i in 0..n {
            for j in 0..m {
                linear[i * m + j] = solved[i * m + j] * root_weights[j] + 0.0;
            }
        }
        let (mut labels, mut shifts, mut rests, mut notes) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for signature in &model.signatures {
            let scaled: Vec<f64> = (0..m)
                .map(|j| signature.signal[from_model[j]] * root_weights[j])
                .collect();
            // What the stains make of the signature, and what they cannot
            // reproduce of it. Only the second part tells the signature
            // apart from the stains.
            let shift: Vec<f64> = (0..n)
                .map(|i| dot(&solved[i * m..(i + 1) * m], &scaled))
                .collect();
            let rest: Vec<f64> = (0..m)
                .map(|j| scaled[j] - dot(&design[j * n..(j + 1) * n], &shift))
                .collect();
            let apart = dot(&rest, &rest) > MIN_INDEPENDENCE * dot(&scaled, &scaled);
            if !apart {
                notes.push(format!(
                    "autofluorescence {:?} cannot be told apart from the outputs of matrix {:?} and was left out",
                    signature.label, matrix.name
                ));
                continue;
            }
            linear.extend((0..m).map(|j| rest[j] * root_weights[j] + 0.0));
            shifts.extend(shift.iter().map(|v| v + 0.0));
            rests.push(rest);
            labels.push(signature.label.clone());
        }
        let mut gram = Vec::with_capacity(rests.len() * rests.len());
        for a in &rests {
            gram.extend(rests.iter().map(|b| dot(a, b) + 0.0));
        }
        if labels.is_empty() {
            return Err(CompError::Singular(format!(
                "no autofluorescence signature can be told apart from the outputs of matrix {:?}",
                matrix.name
            )));
        }
        let mut outputs = matrix.output_names();
        outputs.push(AF_OUTPUT.to_string());
        outputs.push(AF_INDEX_OUTPUT.to_string());
        Ok(AfUnmixer {
            outputs,
            inputs,
            stains: n,
            labels,
            fit: AfFit::default(),
            linear,
            shifts,
            gram,
            notes,
        })
    }

    /// The same unmixer fitting the signatures as `fit` says.
    #[must_use]
    pub fn with_fit(mut self, fit: AfFit) -> AfUnmixer {
        self.fit = fit;
        self
    }

    /// How the signatures are fitted to an event.
    pub fn fit(&self) -> AfFit {
        self.fit
    }

    /// Prepares `matrix` and `model` for `file`, matching detectors to
    /// `$PnN`.
    pub fn for_file<S: ReadAt>(
        matrix: &SpilloverMatrix,
        model: &AfModel,
        file: &FcsFile<S>,
    ) -> Result<AfUnmixer, CompError> {
        let names: Vec<&str> = file.parameters().iter().map(|p| p.name.as_str()).collect();
        AfUnmixer::new(matrix, model, &names)
    }

    /// The names of the outputs: those of the matrix, then [`AF_OUTPUT`]
    /// and [`AF_INDEX_OUTPUT`].
    pub fn output_names(&self) -> &[String] {
        &self.outputs
    }

    /// The position of the output called `name`.
    pub fn output_index(&self, name: &str) -> Option<usize> {
        self.outputs.iter().position(|output| output == name)
    }

    /// The file parameters the outputs are computed from, in the order of
    /// the matrix's detectors.
    pub fn inputs(&self) -> &[usize] {
        &self.inputs
    }

    /// The labels of the signatures in use. The value `k` of
    /// [`AF_INDEX_OUTPUT`] stands for `signature_labels()[k - 1]`.
    pub fn signature_labels(&self) -> &[String] {
        &self.labels
    }

    /// Things the caller should pass on to the user, such as a signature
    /// that was left out.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Computes every output for a run of events held in memory.
    ///
    /// `raw[j]` holds the values of input `j` (see [`AfUnmixer::inputs`])
    /// and all of them must have the same length. The result has one vector
    /// per output.
    pub fn apply(&self, raw: &[&[f64]]) -> Result<Vec<Vec<f64>>, CompError> {
        Ok(self.in_memory(raw)?.out)
    }

    /// The amount of every signature for a run of events held in memory,
    /// one vector per signature in the order of
    /// [`AfUnmixer::signature_labels`]. `raw` is as for
    /// [`AfUnmixer::apply`]. For views that show what a cell's glow is made
    /// of.
    pub fn signature_amounts(&self, raw: &[&[f64]]) -> Result<Vec<Vec<f64>>, CompError> {
        let mut work = Work {
            keep_amounts: true,
            ..Work::default()
        };
        self.in_memory_with(raw, &mut work)?;
        Ok(work.per_signature)
    }

    fn in_memory(&self, raw: &[&[f64]]) -> Result<Work, CompError> {
        let mut work = Work::default();
        self.in_memory_with(raw, &mut work)?;
        Ok(work)
    }

    fn in_memory_with(&self, raw: &[&[f64]], work: &mut Work) -> Result<(), CompError> {
        if raw.len() != self.inputs.len() {
            return Err(CompError::Invalid(format!(
                "{} columns given for {} inputs",
                raw.len(),
                self.inputs.len()
            )));
        }
        let events = raw.first().map_or(0, |c| c.len());
        if raw.iter().any(|c| c.len() != events) {
            return Err(CompError::Invalid("the input columns differ in length".into()));
        }
        self.unmix(
            events,
            |j, buffer| {
                buffer.extend_from_slice(raw[j]);
                Ok(())
            },
            work,
        )
    }

    /// Fills `work.out` with every output for `events` events. `load(j,
    /// buffer)` must append the `events` values of input `j` to `buffer`.
    ///
    /// The sums run over the inputs in order, in 64-bit floats, so the same
    /// values always give the same result, whatever the block size.
    fn unmix(
        &self,
        events: usize,
        mut load: impl FnMut(usize, &mut Vec<f64>) -> Result<(), CompError>,
        work: &mut Work,
    ) -> Result<(), CompError> {
        let (n, m, signatures) = (self.stains, self.inputs.len(), self.labels.len());
        work.sums.resize(n + signatures, Vec::new());
        for sum in &mut work.sums {
            sum.clear();
            sum.resize(events, 0.0);
        }
        for j in 0..m {
            work.buffer.clear();
            load(j, &mut work.buffer)?;
            if work.buffer.len() != events {
                return Err(CompError::Invalid(format!(
                    "input {j} gave {} values for {events} events",
                    work.buffer.len()
                )));
            }
            for (row, sum) in work.sums.iter_mut().enumerate() {
                let coefficient = self.linear[row * m + j];
                if coefficient == 0.0 {
                    continue;
                }
                for (total, value) in sum.iter_mut().zip(&work.buffer) {
                    *total += coefficient * *value;
                }
            }
        }
        work.out.resize(n + 2, Vec::new());
        for out in &mut work.out {
            out.clear();
            out.resize(events, 0.0);
        }
        let mut along = vec![0.0; signatures];
        work.mix.resize(signatures);
        if work.keep_amounts {
            work.per_signature.resize(signatures, Vec::new());
            for amounts in &mut work.per_signature {
                amounts.clear();
                amounts.resize(events, 0.0);
            }
        }
        for event in 0..events {
            for (k, value) in along.iter_mut().enumerate() {
                *value = work.sums[n + k][event];
            }
            match self.fit {
                AfFit::Mix => work.mix.solve(&self.gram, &along),
                AfFit::One => work.mix.best_one(&self.gram, &along),
            }
            let amounts = &work.mix.amounts;
            let (mut total, mut largest, mut index) = (0.0, 0.0, 0usize);
            for i in 0..n {
                work.out[i][event] = work.sums[i][event];
            }
            for (k, amount) in amounts.iter().enumerate() {
                if *amount > 0.0 {
                    if work.keep_amounts {
                        work.per_signature[k][event] = *amount;
                    }
                    for i in 0..n {
                        work.out[i][event] -= amount * self.shifts[k * n + i];
                    }
                    total += amount;
                    if *amount > largest {
                        largest = *amount;
                        index = k + 1;
                    }
                }
            }
            work.out[n][event] = total;
            work.out[n + 1][event] = index as f64;
        }
        Ok(())
    }

    /// The cache key of output `output` stored as `value_type`.
    ///
    /// Every output depends on which signature each event gets, and so on
    /// the whole matrix and every signature. Two unmixers therefore give an
    /// output the same key exactly when they compute all outputs from the
    /// same parameters with the same numbers. Names play no part.
    pub fn column_key(&self, output: usize, value_type: ValueType) -> Option<ColumnKey> {
        if output >= self.outputs.len() {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(KEY_DOMAIN);
        hash.update([match value_type {
            ValueType::F32 => 1u8,
            ValueType::F64 => 2u8,
        }]);
        hash.update([match self.fit {
            AfFit::Mix => 1u8,
            AfFit::One => 2u8,
        }]);
        hash.update((output as u64).to_le_bytes());
        hash.update((self.stains as u64).to_le_bytes());
        hash.update((self.inputs.len() as u64).to_le_bytes());
        for input in &self.inputs {
            hash.update((*input as u64).to_le_bytes());
        }
        for numbers in [&self.linear, &self.shifts, &self.gram] {
            hash.update((numbers.len() as u64).to_le_bytes());
            for number in numbers {
                hash.update(number.to_bits().to_le_bytes());
            }
        }
        let digest = hash.finalize();
        let mut id = [0u8; 16];
        id.copy_from_slice(&digest[..16]);
        Some(ColumnKey::Derived(u128::from_le_bytes(id)))
    }

    /// The outputs for `file` as cache columns of 32-bit floats, in the
    /// order of [`AfUnmixer::output_names`]. See [`AfUnmixer::columns_as`].
    pub fn columns<S: ReadAt>(
        &self,
        cache: &EventCache,
        file: &FcsFile<S>,
        source: SourceId,
    ) -> Result<Vec<Column>, CompError> {
        self.columns_as(cache, file, source, ValueType::F32)
    }

    /// The outputs for `file` as cache columns stored as `value_type`.
    ///
    /// `source` must be [`SourceId::of`] the same file, and the unmixer
    /// must have been made for it (see [`AfUnmixer::for_file`]). Outputs
    /// that are in the cache are returned as they are. The missing ones are
    /// computed together in one pass over the FCS file, in 64-bit floats,
    /// and stored. Memory use does not depend on the size of the file:
    /// about 1 MiB of events is in memory at a time, charged to the cache's
    /// budget.
    pub fn columns_as<S: ReadAt>(
        &self,
        cache: &EventCache,
        file: &FcsFile<S>,
        source: SourceId,
        value_type: ValueType,
    ) -> Result<Vec<Column>, CompError> {
        let parameters = file.parameters().len();
        if let Some(bad) = self.inputs.iter().find(|input| **input >= parameters) {
            return Err(CompError::Mismatch(format!(
                "the matrix was prepared for a file with a parameter {bad}, and this file has {parameters}"
            )));
        }
        let keys: Vec<ColumnKey> = (0..self.outputs.len())
            .filter_map(|output| self.column_key(output, value_type))
            .collect();
        let mut found = Vec::with_capacity(keys.len());
        for key in &keys {
            found.push(cache.lookup(source, *key)?);
        }
        let missing: Vec<usize> = (0..keys.len())
            .filter(|output| found[*output].is_none())
            .collect();
        if !missing.is_empty() {
            let built = self.build(cache, file, source, &missing, &keys, value_type)?;
            for (output, column) in missing.iter().zip(built) {
                found[*output] = Some(column);
            }
        }
        found.into_iter().collect::<Option<Vec<_>>>().ok_or_else(|| {
            CompError::Cache(CacheError::Invalid(
                "a column vanished while it was being built".into(),
            ))
        })
    }

    /// Computes the outputs `missing` in one pass over `file` and stores
    /// them as one pack.
    fn build<S: ReadAt>(
        &self,
        cache: &EventCache,
        file: &FcsFile<S>,
        source: SourceId,
        missing: &[usize],
        keys: &[ColumnKey],
        value_type: ValueType,
    ) -> Result<Vec<Column>, CompError> {
        let specs: Vec<(ColumnKey, ValueType)> =
            missing.iter().map(|output| (keys[*output], value_type)).collect();
        let events = file.event_count();
        let row_bytes = file.layout().event_bytes().max(1);
        let block_events = (BLOCK_BYTES / row_bytes).max(1);
        // Per event of a block: the raw row, one decoded value, one running
        // sum per stain and signature, every output, and one value on its
        // way into the pack.
        let per_event = row_bytes as u64
            + 8
            + 8 * (self.stains + self.labels.len()) as u64
            + 8 * self.outputs.len() as u64
            + 8;
        let scratch = (block_events as u64).saturating_mul(per_event);
        let mut builder = cache.builder_with_scratch(source, events, &specs, scratch)?;

        let mut work = Work::default();
        let mut narrow: Vec<f32> = Vec::new();
        let mut reader = file.events_in(0..events, block_events)?;
        while let Some(block) = reader.next_block()? {
            self.unmix(
                block.len(),
                |input, buffer| Ok(block.column(self.inputs[input], buffer)?),
                &mut work,
            )?;
            for (slot, output) in missing.iter().enumerate() {
                let values = &work.out[*output];
                match value_type {
                    ValueType::F32 => {
                        narrow.clear();
                        narrow.extend(values.iter().map(|v| *v as f32));
                        builder.push_f32(slot, &narrow)?;
                    }
                    ValueType::F64 => builder.push_f64(slot, values)?,
                }
            }
        }
        Ok(builder.finish()?)
    }
}

/// Buffers reused from block to block.
#[derive(Default)]
struct Work {
    buffer: Vec<f64>,
    sums: Vec<Vec<f64>>,
    out: Vec<Vec<f64>>,
    mix: Mix,
    /// Whether to fill `per_signature` with every signature's amounts.
    keep_amounts: bool,
    per_signature: Vec<Vec<f64>>,
}

/// The amounts of the signatures for one event.
///
/// With `G` the products of the signatures' parts outside the stains
/// (`AfUnmixer::gram`) and `s` the products of those parts with the event,
/// the residual of the fit with amounts `c` is a constant minus
/// `2 s.c - c.G c`. [`Mix::solve`] finds the `c` without a value below
/// zero that makes it smallest, and [`Mix::best_one`] the best `c` with a
/// single value.
#[derive(Default)]
struct Mix {
    amounts: Vec<f64>,
    /// The signatures that are free to be above zero, in the order they
    /// were let in.
    free: Vec<usize>,
    /// Signatures that cannot be let in for this event.
    barred: Vec<bool>,
    trial: Vec<f64>,
    factor: Vec<f64>,
}

impl Mix {
    fn resize(&mut self, signatures: usize) {
        self.amounts.resize(signatures, 0.0);
        self.barred.resize(signatures, false);
    }

    /// The signature that removes the most residual on its own, among
    /// those with an amount above zero. The first wins a tie.
    fn best_one(&mut self, gram: &[f64], along: &[f64]) {
        let k = along.len();
        self.amounts.fill(0.0);
        let mut best: Option<(usize, f64)> = None;
        let mut most = 0.0;
        for (at, value) in along.iter().enumerate() {
            if *value > 0.0 {
                let own = gram[at * k + at];
                let removed = value * value / own;
                if removed > most {
                    most = removed;
                    best = Some((at, value / own));
                }
            }
        }
        if let Some((at, amount)) = best {
            self.amounts[at] = amount;
        }
    }

    /// The least-squares amounts with none below zero, by the active-set
    /// method of Lawson and Hanson: signatures are let in one at a time,
    /// the one that would lower the residual fastest first, and a
    /// signature whose amount would turn negative is put out again.
    fn solve(&mut self, gram: &[f64], along: &[f64]) {
        let k = along.len();
        self.amounts.fill(0.0);
        self.barred.fill(false);
        self.free.clear();
        // Every pass lets one signature in, and a signature that is put
        // out the moment it comes in is barred, so the passes are bounded.
        for _ in 0..3 * k + 3 {
            // How fast the residual falls when each signature grows.
            let mut next: Option<(usize, f64)> = None;
            for at in 0..k {
                if self.barred[at] || self.free.contains(&at) {
                    continue;
                }
                let held: f64 = self
                    .free
                    .iter()
                    .map(|f| gram[at * k + f] * self.amounts[*f])
                    .sum();
                let slope = along[at] - held;
                if slope > 1e-12 * (along[at].abs() + held.abs()) && next.is_none_or(|(_, best)| slope > best)
                {
                    next = Some((at, slope));
                }
            }
            let Some((entering, _)) = next else {
                break;
            };
            self.free.push(entering);
            if !self.fit_free(gram, along) {
                self.free.pop();
                self.barred[entering] = true;
                continue;
            }
            // Walk from the amounts so far towards the fit of the free
            // signatures, stopping where the first one reaches zero.
            while self.trial.iter().any(|v| *v <= 0.0) {
                let mut step = f64::INFINITY;
                let mut leaving = 0;
                for (slot, f) in self.free.iter().enumerate() {
                    if self.trial[slot] <= 0.0 {
                        let gap = self.amounts[*f] - self.trial[slot];
                        let here = if gap > 0.0 { self.amounts[*f] / gap } else { 0.0 };
                        if here < step {
                            step = here;
                            leaving = slot;
                        }
                    }
                }
                for (slot, f) in self.free.iter().enumerate() {
                    self.amounts[*f] += step * (self.trial[slot] - self.amounts[*f]);
                }
                let left = self.free.remove(leaving);
                self.amounts[left] = 0.0;
                if left == entering {
                    self.barred[entering] = true;
                }
                if self.free.is_empty() || !self.fit_free(gram, along) {
                    break;
                }
            }
            if self.trial.len() == self.free.len() && self.trial.iter().all(|v| *v > 0.0) {
                for (slot, f) in self.free.iter().enumerate() {
                    self.amounts[*f] = self.trial[slot];
                }
            }
        }
    }

    /// Fills `trial` with the unrestricted fit of the free signatures, by
    /// Cholesky factorisation. False when they are not independent enough
    /// to be fitted together.
    fn fit_free(&mut self, gram: &[f64], along: &[f64]) -> bool {
        let (k, q) = (along.len(), self.free.len());
        self.factor.clear();
        self.factor.resize(q * q, 0.0);
        for row in 0..q {
            for col in 0..=row {
                let mut value = gram[self.free[row] * k + self.free[col]];
                for before in 0..col {
                    value -= self.factor[row * q + before] * self.factor[col * q + before];
                }
                if row == col {
                    let independent = value > 1e-10 * gram[self.free[row] * k + self.free[row]];
                    if !independent {
                        return false;
                    }
                    self.factor[row * q + row] = value.sqrt();
                } else {
                    self.factor[row * q + col] = value / self.factor[col * q + col];
                }
            }
        }
        self.trial.clear();
        self.trial.extend(self.free.iter().map(|f| along[*f]));
        for row in 0..q {
            for before in 0..row {
                self.trial[row] -= self.factor[row * q + before] * self.trial[before];
            }
            self.trial[row] /= self.factor[row * q + row];
        }
        for row in (0..q).rev() {
            for after in row + 1..q {
                self.trial[row] -= self.factor[after * q + row] * self.trial[after];
            }
            self.trial[row] /= self.factor[row * q + row];
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{self, BuildOptions, StainControl};
    use crate::unmix::Unmixer;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    /// Repeatable numbers between 0 and 1.
    struct Random(u64);

    impl Random {
        fn unit(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }

        /// Roughly bell-shaped around zero, with a spread of about 1.
        fn noise(&mut self) -> f64 {
            (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
        }
    }

    const DETECTORS: [&str; 8] = ["V1-A", "V2-A", "V3-A", "B1-A", "B2-A", "B3-A", "R1-A", "R2-A"];

    /// Three kinds of autofluorescence that differ in colour.
    const GLOWS: [[f64; 8]; 3] = [
        [1.0, 0.7, 0.4, 0.2, 0.1, 0.05, 0.02, 0.01],
        [0.1, 0.3, 0.6, 1.0, 0.7, 0.3, 0.1, 0.05],
        [0.02, 0.05, 0.1, 0.2, 0.4, 0.6, 1.0, 0.8],
    ];

    /// Two stains.
    const STAINS: [[f64; 8]; 2] = [
        [0.0, 0.05, 1.0, 0.3, 0.05, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.05, 0.3, 1.0, 0.2, 0.0],
    ];

    /// Events made of one glow each, with amounts of the stains and noise.
    /// Returns the events by detector, the glow of each event and the
    /// amounts of the stains.
    fn events(count: usize, seed: u64, stained: bool) -> (Vec<Vec<f64>>, Vec<usize>, Vec<[f64; 2]>) {
        let mut random = Random(seed);
        let mut raw = vec![Vec::new(); 8];
        let (mut kinds, mut amounts) = (Vec::new(), Vec::new());
        for event in 0..count {
            let kind = event % 3;
            let glow = 500.0 + 4500.0 * random.unit();
            let stain = if stained {
                [3000.0 * random.unit(), 8000.0 * random.unit()]
            } else {
                [0.0, 0.0]
            };
            for (j, column) in raw.iter_mut().enumerate() {
                column.push(
                    glow * GLOWS[kind][j]
                        + stain[0] * STAINS[0][j]
                        + stain[1] * STAINS[1][j]
                        + 5.0 * random.noise(),
                );
            }
            kinds.push(kind);
            amounts.push(stain);
        }
        (raw, kinds, amounts)
    }

    fn unstained(count: usize, seed: u64) -> UnstainedEvents {
        let (raw, _, _) = events(count, seed, false);
        let mut set = UnstainedEvents::new(&names(&DETECTORS)).unwrap();
        set.push(&raw.iter().map(Vec::as_slice).collect::<Vec<_>>())
            .unwrap();
        set
    }

    fn stains() -> SpilloverMatrix {
        SpilloverMatrix::spectral(
            "stains",
            vec![Output::labelled("V3-A", "BV510"), Output::labelled("B3-A", "PE")],
            names(&DETECTORS),
            STAINS.concat(),
        )
        .unwrap()
    }

    fn cosine(a: &[f64], b: &[f64]) -> f64 {
        dot(a, b) / (norm(a) * norm(b))
    }

    #[test]
    fn at_most_the_limit_is_kept_at_even_steps() {
        assert!((0..10).all(|rank| kept(rank, 10, 10)));
        let picked: Vec<u64> = (0..10).filter(|rank| kept(*rank, 10, 4)).collect();
        assert_eq!(picked, [2, 4, 7, 9]);
        assert_eq!(
            (0..1_000_003)
                .filter(|rank| kept(*rank, 1_000_003, 20_000))
                .count(),
            20_000
        );

        let detectors = names(&["A", "B"]);
        let mut set = UnstainedEvents::new(&detectors).unwrap().with_limit(3);
        let a: Vec<f64> = (0..9).map(f64::from).collect();
        let b: Vec<f64> = (0..9).map(|v| f64::from(v) * 10.0).collect();
        assert_eq!(set.push(&[&a, &b]).unwrap(), 3);
        assert_eq!(set.event(0), Some(&[2.0, 20.0][..]));
        assert_eq!(set.event(2), Some(&[8.0, 80.0][..]));
        assert_eq!(set.event(3), None);
        // A second sample has its own allowance, and events that are not
        // numbers are left out.
        assert_eq!(set.push(&[&[1.0, f64::NAN], &[1.0, 1.0]]).unwrap(), 1);
        assert_eq!(set.len(), 4);
        assert!(set.push(&[&a]).is_err());
        assert!(set.push(&[&a, &b[..3]]).is_err());
        assert!(UnstainedEvents::new(&names(&["A", "A"])).is_err());
        assert!(UnstainedEvents::new(&[]).is_err());
    }

    #[test]
    fn the_three_glows_of_a_mixed_sample_are_found() {
        let model = AfModel::discover(&unstained(6000, 7), &AfOptions::default()).unwrap();
        assert_eq!(model.signatures().len(), 3);
        for glow in &GLOWS {
            let closest = model
                .signatures()
                .iter()
                .map(|s| cosine(&s.signal, glow))
                .fold(0.0, f64::max);
            assert!(closest > 0.9999, "closest cosine {closest}");
        }
        for (at, signature) in model.signatures().iter().enumerate() {
            assert_eq!(signature.label, format!("AF {}", at + 1));
            assert_eq!(signature.events, 2000);
            assert_eq!(signature.signal.iter().copied().fold(0.0, f64::max), 1.0);
            // Amounts run evenly from 500 to 5000.
            assert!(
                (signature.brightness - 2750.0).abs() < 150.0,
                "{}",
                signature.brightness
            );
        }
        assert!(model.explained().unwrap() > 0.999);
        // The same events give the same model.
        assert_eq!(
            model,
            AfModel::discover(&unstained(6000, 7), &AfOptions::default()).unwrap()
        );
        assert_eq!(model.rows().len(), 3);
        assert_eq!(model.rows()[0].signal, model.signatures()[0].signal);
    }

    #[test]
    fn a_uniform_sample_gives_one_signature() {
        let mut random = Random(11);
        let mut raw = vec![Vec::new(); 8];
        for _ in 0..4000 {
            let glow = 200.0 + 3000.0 * random.unit();
            for (j, column) in raw.iter_mut().enumerate() {
                column.push(glow * GLOWS[1][j] + 5.0 * random.noise());
            }
        }
        let mut set = UnstainedEvents::new(&names(&DETECTORS)).unwrap();
        set.push(&raw.iter().map(Vec::as_slice).collect::<Vec<_>>())
            .unwrap();
        let model = AfModel::discover(&set, &AfOptions::default()).unwrap();
        assert_eq!(model.signatures().len(), 1);
        assert!(cosine(&model.signatures()[0].signal, &GLOWS[1]) > 0.99999);
    }

    #[test]
    fn the_options_bound_the_search() {
        let set = unstained(6000, 7);
        let one = AfModel::discover(
            &set,
            &AfOptions {
                max_signatures: 1,
                ..AfOptions::default()
            },
        )
        .unwrap();
        assert_eq!(one.signatures().len(), 1);
        assert_eq!(one.signatures()[0].events, 6000);
        let two = AfModel::discover(
            &set,
            &AfOptions {
                max_signatures: 2,
                ..AfOptions::default()
            },
        )
        .unwrap();
        assert_eq!(two.signatures().len(), 2);
        assert!(two.explained().unwrap() > one.explained().unwrap());
        // No group may be smaller than half the sample, so nothing splits.
        let large = AfModel::discover(
            &set,
            &AfOptions {
                min_events: 3001,
                ..AfOptions::default()
            },
        )
        .unwrap();
        assert_eq!(large.signatures().len(), 1);
        // Groups that are never merged stay as many as were split off, and
        // groups that are always merged end as one.
        let never = AfModel::discover(
            &set,
            &AfOptions {
                min_gain: 0.0,
                max_signatures: 5,
                ..AfOptions::default()
            },
        )
        .unwrap();
        assert_eq!(never.signatures().len(), 5);
        let always = AfModel::discover(
            &set,
            &AfOptions {
                min_gain: 1.0,
                ..AfOptions::default()
            },
        )
        .unwrap();
        assert_eq!(always.signatures().len(), 1);
    }

    #[test]
    fn a_few_very_bright_events_do_not_get_a_signature() {
        let (mut raw, _, _) = events(6000, 7, false);
        // Thirty events of another colour, a thousand times brighter.
        for event in 0..30 {
            for (j, column) in raw.iter_mut().enumerate() {
                column.push(3.0e6 * [0.0, 0.0, 0.0, 0.0, 0.0, 0.1, 0.5, 1.0][j] + f64::from(event));
            }
        }
        let mut set = UnstainedEvents::new(&names(&DETECTORS)).unwrap();
        set.push(&raw.iter().map(Vec::as_slice).collect::<Vec<_>>())
            .unwrap();
        let model = AfModel::discover(&set, &AfOptions::default()).unwrap();
        assert_eq!(model.signatures().len(), 3);
        for glow in &GLOWS {
            let closest = model
                .signatures()
                .iter()
                .map(|s| cosine(&s.signal, glow))
                .fold(0.0, f64::max);
            assert!(closest > 0.999, "closest cosine {closest}");
        }
    }

    #[test]
    fn signatures_become_rows_of_a_matrix() {
        let model = AfModel::discover(&unstained(6000, 7), &AfOptions::default()).unwrap();
        let mut plain = stains();
        plain.prefix = "Unmixed-".into();
        plain.suffix = "-x".into();
        plain.attributes.push(("version".into(), "3".into()));
        plain
            .set_weights(Some(vec![1.0, 2.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5]))
            .unwrap();
        let extended = model.add_rows_to(&plain).unwrap();
        assert!(extended.spectral);
        assert_eq!(extended.outputs().len(), 5);
        assert_eq!(extended.detectors(), plain.detectors());
        assert_eq!(extended.row(0), plain.row(0));
        assert_eq!(extended.row(1), plain.row(1));
        assert_eq!(
            (&extended.name, &extended.prefix, &extended.suffix),
            (&plain.name, &plain.prefix, &plain.suffix)
        );
        assert_eq!(extended.attributes, plain.attributes);
        assert_eq!(extended.weights(), plain.weights());
        for (at, signature) in model.signatures().iter().enumerate() {
            assert_eq!(extended.row(2 + at).unwrap(), signature.signal);
            assert_eq!(
                extended.outputs()[2 + at].label.as_deref(),
                Some(signature.label.as_str())
            );
        }
        // Each is named after its brightest detector, and the glow that
        // peaks where a stain is named takes its next brightest.
        let mut named: Vec<&str> = extended.outputs()[2..]
            .iter()
            .map(|o| o.detector.as_str())
            .collect();
        named.sort_unstable();
        assert_eq!(named, ["B1-A", "R1-A", "V1-A"]);

        // The rows take the glow out of the stains.
        let (raw, _, amounts) = events(6000, 21, true);
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        let out = Unmixer::new(&model.add_rows_to(&stains()).unwrap(), &DETECTORS)
            .unwrap()
            .apply(&columns)
            .unwrap();
        for output in 0..2 {
            let error = (out[output]
                .iter()
                .zip(&amounts)
                .map(|(v, a)| (v - a[output]).powi(2))
                .sum::<f64>()
                / 6000.0)
                .sqrt();
            assert!(error < 15.0, "error {error}");
        }

        // A model for other detectors, and a matrix with no room for rows.
        let other = AfModel::from_signatures(
            &names(&["X", "Y"]),
            vec![AfSignature {
                label: "other".into(),
                signal: vec![1.0, 0.5],
                events: 0,
                brightness: 0.0,
            }],
        )
        .unwrap();
        assert!(matches!(
            other.add_rows_to(&stains()),
            Err(CompError::Mismatch(_))
        ));
        let square =
            SpilloverMatrix::compensation("square", names(&["V1-A", "V2-A"]), vec![1.0, 0.1, 0.2, 1.0])
                .unwrap();
        assert!(model.add_rows_to(&square).is_err());
    }

    #[test]
    fn a_mix_is_the_best_fit_with_no_signature_below_zero() {
        let model = AfModel::discover(&unstained(6000, 7), &AfOptions::default()).unwrap();
        let per_cell = AfUnmixer::new(&stains(), &model, &DETECTORS).unwrap();
        assert_eq!(per_cell.fit(), AfFit::Mix);
        // Events whose glow is a mix of two kinds, some with none, and
        // some below zero.
        let mut random = Random(29);
        let mut raw = vec![Vec::new(); 8];
        for event in 0..4000 {
            let (a, b) = (event % 3, (event + 1) % 3);
            let (first, second) = (4000.0 * random.unit(), 4000.0 * random.unit());
            let scale = if event % 10 == 0 { 0.0 } else { 1.0 };
            let offset = if event % 25 == 0 { -60.0 } else { 0.0 };
            let stain = [2000.0 * random.unit(), 5000.0 * random.unit()];
            for (j, column) in raw.iter_mut().enumerate() {
                column.push(
                    scale * (first * GLOWS[a][j] + second * GLOWS[b][j])
                        + stain[0] * STAINS[0][j]
                        + stain[1] * STAINS[1][j]
                        + offset
                        + 5.0 * random.noise(),
                );
            }
        }
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        let out = per_cell.apply(&columns).unwrap();
        let amounts = per_cell.signature_amounts(&columns).unwrap();
        assert_eq!(amounts.len(), 3);
        let (mut several, mut none) = (0, 0);
        for event in 0..4000 {
            // What the fit leaves of the event.
            let left: Vec<f64> = (0..8)
                .map(|j| {
                    columns[j][event]
                        - out[0][event] * STAINS[0][j]
                        - out[1][event] * STAINS[1][j]
                        - (0..3)
                            .map(|k| amounts[k][event] * model.signatures()[k].signal[j])
                            .sum::<f64>()
                })
                .collect();
            let size = norm(&columns.iter().map(|c| c[event]).collect::<Vec<_>>()).max(1.0);
            // A least-squares fit is best when what it leaves has nothing
            // of any stain in it, nothing of any signature in use, and
            // nothing that a signature not in use could take out.
            for stain in &STAINS {
                assert!(dot(&left, stain).abs() < 1e-8 * size, "event {event}");
            }
            let mut in_use = 0;
            for (amount, signature) in amounts.iter().zip(model.signatures()) {
                let along = dot(&left, &signature.signal);
                assert!(amount[event] >= 0.0);
                if amount[event] > 0.0 {
                    in_use += 1;
                    assert!(along.abs() < 1e-8 * size, "event {event}: {along}");
                } else {
                    assert!(along < 1e-8 * size, "event {event}: {along}");
                }
            }
            several += usize::from(in_use > 1);
            none += usize::from(in_use == 0);
            // The summed amount and the largest signature.
            let total: f64 = (0..3).map(|k| amounts[k][event]).sum();
            assert!((out[2][event] - total).abs() <= 1e-9 * total.max(1.0));
            let largest = (0..3).fold(0, |best, k| {
                if amounts[k][event] > amounts[best][event] {
                    k
                } else {
                    best
                }
            });
            let index = if total > 0.0 { (largest + 1) as f64 } else { 0.0 };
            assert_eq!(out[3][event], index, "event {event}");
        }
        assert!(several > 3000, "{several} events use several signatures");
        assert!(none > 0, "no event went without a signature");
    }

    #[test]
    fn samples_without_signal_are_refused() {
        let detectors = names(&["A", "B"]);
        let empty = UnstainedEvents::new(&detectors).unwrap();
        assert!(matches!(
            AfModel::discover(&empty, &AfOptions::default()),
            Err(CompError::Invalid(_))
        ));
        let mut zeros = UnstainedEvents::new(&detectors).unwrap();
        zeros.push(&[&[0.0, 0.0], &[0.0, 0.0]]).unwrap();
        assert!(AfModel::discover(&zeros, &AfOptions::default()).is_err());
        let mut below = UnstainedEvents::new(&detectors).unwrap();
        below.push(&[&[-1.0, -2.0], &[-3.0, -1.0]]).unwrap();
        assert!(AfModel::discover(&below, &AfOptions::default()).is_err());
    }

    #[test]
    fn known_signatures_are_scaled_to_their_peak() {
        let detectors = names(&["A", "B", "C"]);
        let signature = |signal: &[f64]| AfSignature {
            label: "saved".into(),
            signal: signal.to_vec(),
            events: 0,
            brightness: 0.0,
        };
        let model = AfModel::from_signatures(&detectors, vec![signature(&[2.0, 4.0, -1.0])]).unwrap();
        assert_eq!(model.signatures()[0].signal, [0.5, 1.0, 0.0]);
        assert_eq!(model.explained(), None);
        assert!(AfModel::from_signatures(&detectors, vec![]).is_err());
        assert!(AfModel::from_signatures(&detectors, vec![signature(&[1.0, 2.0])]).is_err());
        assert!(AfModel::from_signatures(&detectors, vec![signature(&[0.0, -1.0, 0.0])]).is_err());
        assert!(AfModel::from_signatures(&detectors, vec![signature(&[1.0, f64::NAN, 0.0])]).is_err());
    }

    #[test]
    fn one_signature_gives_what_a_matrix_row_gives() {
        let detectors = names(&DETECTORS);
        let model = AfModel::discover(
            &unstained(3000, 3),
            &AfOptions {
                max_signatures: 1,
                ..AfOptions::default()
            },
        )
        .unwrap();
        // The same signature as a row of the matrix.
        let stain = |label: &str, primary: usize, signal: &[f64; 8]| StainControl {
            label: label.into(),
            primary: Some(primary),
            positive: signal.to_vec(),
            negative: vec![0.0; 8],
        };
        let with_row = controls::build_spectral(
            "with a row",
            &detectors,
            &[stain("BV510", 2, &STAINS[0]), stain("PE", 5, &STAINS[1])],
            &model.rows(),
            BuildOptions::default(),
        )
        .unwrap();
        let by_row = Unmixer::new(&with_row, &DETECTORS).unwrap();
        let per_cell = AfUnmixer::new(&stains(), &model, &DETECTORS).unwrap();
        assert_eq!(
            per_cell.output_names(),
            ["Comp-V3-A", "Comp-B3-A", AF_OUTPUT, AF_INDEX_OUTPUT]
        );
        assert_eq!(per_cell.signature_labels(), ["AF 1"]);

        let (raw, _, _) = events(5000, 5, true);
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        let want = by_row.apply(&columns).unwrap();
        let got = per_cell.apply(&columns).unwrap();
        for event in 0..5000 {
            // Every event here glows, so the fit never goes below zero.
            assert_eq!(got[3][event], 1.0);
            for output in 0..3 {
                let (g, w) = (got[output][event], want[output][event]);
                assert!(
                    (g - w).abs() <= 1e-9 * w.abs().max(1.0),
                    "output {output}: {g} against {w}"
                );
            }
        }
    }

    #[test]
    fn with_one_signature_per_event_each_gets_the_smallest_residual() {
        let model = AfModel::discover(&unstained(6000, 7), &AfOptions::default()).unwrap();
        let per_cell = AfUnmixer::new(&stains(), &model, &DETECTORS)
            .unwrap()
            .with_fit(AfFit::One);
        assert_eq!(per_cell.fit(), AfFit::One);
        let (mut raw, _, _) = events(3000, 9, true);
        // Some events with no glow at all, and some below zero.
        let mut random = Random(13);
        for column in &mut raw {
            for _ in 0..200 {
                column.push(-40.0 * random.unit());
            }
        }
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        let got = per_cell.apply(&columns).unwrap();

        // The slow way: solve the fit of the stains with each signature in
        // turn, and keep the one that leaves the least.
        let (n, m) = (2, 8);
        let mut fits = Vec::new();
        for signature in model.signatures() {
            let mut design = vec![0.0; m * (n + 1)];
            for j in 0..m {
                design[j * (n + 1)] = STAINS[0][j];
                design[j * (n + 1) + 1] = STAINS[1][j];
                design[j * (n + 1) + 2] = signature.signal[j];
            }
            fits.push((linalg::pseudo_inverse(m, n + 1, &design).unwrap(), design));
        }
        let mut plain_design = vec![0.0; m * n];
        for j in 0..m {
            plain_design[j * n] = STAINS[0][j];
            plain_design[j * n + 1] = STAINS[1][j];
        }
        let plain = linalg::pseudo_inverse(m, n, &plain_design).unwrap();
        let mut unglowing = 0;
        for event in 0..columns[0].len() {
            let y: Vec<f64> = columns.iter().map(|c| c[event]).collect();
            let mut best: Option<(usize, Vec<f64>, f64)> = None;
            for (k, (solved, design)) in fits.iter().enumerate() {
                let x: Vec<f64> = (0..=n).map(|i| dot(&solved[i * m..(i + 1) * m], &y)).collect();
                if x[n] <= 0.0 {
                    continue;
                }
                let left: f64 = (0..m)
                    .map(|j| (y[j] - dot(&design[j * (n + 1)..(j + 1) * (n + 1)], &x)).powi(2))
                    .sum();
                if best.as_ref().is_none_or(|b| left < b.2) {
                    best = Some((k, x, left));
                }
            }
            let (index, want) = match best {
                Some((k, x, _)) => ((k + 1) as f64, x),
                None => {
                    unglowing += 1;
                    let x: Vec<f64> = (0..n).map(|i| dot(&plain[i * m..(i + 1) * m], &y)).collect();
                    (0.0, vec![x[0], x[1], 0.0])
                }
            };
            assert_eq!(got[3][event], index, "event {event}");
            for output in 0..3 {
                let (g, w) = (got[output][event], want[output]);
                assert!(
                    (g - w).abs() <= 1e-9 * w.abs().max(1.0),
                    "event {event} output {output}: {g} against {w}"
                );
            }
        }
        assert!(unglowing > 0, "no event went without a signature");
    }

    #[test]
    fn per_cell_removal_recovers_the_stains_of_a_mixed_sample() {
        let detectors = names(&DETECTORS);
        let set = unstained(6000, 7);
        let model = AfModel::discover(&set, &AfOptions::default()).unwrap();
        let per_cell = AfUnmixer::new(&stains(), &model, &DETECTORS).unwrap();
        let (raw, kinds, amounts) = events(6000, 21, true);
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        let got = per_cell.apply(&columns).unwrap();

        // The signature each event was given is the one of its glow.
        let mut of_kind = [0usize; 3];
        for (kind, glow) in GLOWS.iter().enumerate() {
            of_kind[kind] = (0..3)
                .max_by(|a, b| {
                    cosine(&model.signatures()[*a].signal, glow)
                        .total_cmp(&cosine(&model.signatures()[*b].signal, glow))
                })
                .unwrap()
                + 1;
        }
        let right = (0..6000)
            .filter(|event| got[3][*event] == of_kind[kinds[*event]] as f64)
            .count();
        assert!(
            right > 5990,
            "{right} of 6000 events got the signature of their glow"
        );

        // One signature for all cells, as a row of the matrix, leaves an
        // error that the per-cell fit does not.
        let one = AfModel::discover(
            &set,
            &AfOptions {
                max_signatures: 1,
                ..AfOptions::default()
            },
        )
        .unwrap();
        let stain = |label: &str, primary: usize, signal: &[f64; 8]| StainControl {
            label: label.into(),
            primary: Some(primary),
            positive: signal.to_vec(),
            negative: vec![0.0; 8],
        };
        let with_row = controls::build_spectral(
            "one row",
            &detectors,
            &[stain("BV510", 2, &STAINS[0]), stain("PE", 5, &STAINS[1])],
            &one.rows(),
            BuildOptions::default(),
        )
        .unwrap();
        let by_row = Unmixer::new(&with_row, &DETECTORS)
            .unwrap()
            .apply(&columns)
            .unwrap();
        for output in 0..2 {
            let error = |values: &[f64]| {
                (values
                    .iter()
                    .zip(&amounts)
                    .map(|(v, a)| (v - a[output]).powi(2))
                    .sum::<f64>()
                    / 6000.0)
                    .sqrt()
            };
            let (per_cell_error, row_error) = (error(&got[output]), error(&by_row[output]));
            assert!(per_cell_error < 15.0, "per-cell error {per_cell_error}");
            assert!(
                row_error > 10.0 * per_cell_error,
                "{row_error} against {per_cell_error}"
            );
        }
    }

    #[test]
    fn matrices_and_models_that_do_not_fit_are_refused() {
        let model = AfModel::discover(&unstained(3000, 3), &AfOptions::default()).unwrap();
        // A detector of the matrix that the file lacks.
        let fewer = &DETECTORS[..7];
        assert!(matches!(
            AfUnmixer::new(&stains(), &model, fewer),
            Err(CompError::Mismatch(_))
        ));
        // A detector of the matrix that the signatures do not cover.
        let narrow = AfModel::from_signatures(
            &names(&DETECTORS[..7]),
            vec![AfSignature {
                label: "narrow".into(),
                signal: GLOWS[0][..7].to_vec(),
                events: 0,
                brightness: 0.0,
            }],
        )
        .unwrap();
        assert!(matches!(
            AfUnmixer::new(&stains(), &narrow, &DETECTORS),
            Err(CompError::Mismatch(_))
        ));
        // As many outputs as detectors leave nothing to see the glow with.
        let square =
            SpilloverMatrix::compensation("square", names(&["V1-A", "V2-A"]), vec![1.0, 0.1, 0.2, 1.0])
                .unwrap();
        assert!(matches!(
            AfUnmixer::new(&square, &model, &DETECTORS),
            Err(CompError::Mismatch(_))
        ));
        // A signature that is one of the stains cannot be told apart.
        let same = |label: &str, signal: &[f64; 8]| AfSignature {
            label: label.into(),
            signal: signal.to_vec(),
            events: 0,
            brightness: 0.0,
        };
        let copy = AfModel::from_signatures(&names(&DETECTORS), vec![same("copy", &STAINS[1])]).unwrap();
        assert!(matches!(
            AfUnmixer::new(&stains(), &copy, &DETECTORS),
            Err(CompError::Singular(_))
        ));
        let mixed = AfModel::from_signatures(
            &names(&DETECTORS),
            vec![same("copy", &STAINS[1]), same("glow", &GLOWS[0])],
        )
        .unwrap();
        let unmixer = AfUnmixer::new(&stains(), &mixed, &DETECTORS).unwrap();
        assert_eq!(unmixer.signature_labels(), ["glow"]);
        assert_eq!(unmixer.notes().len(), 1);
        // The wrong number of columns, or columns of different lengths.
        assert!(unmixer.apply(&[&[1.0]]).is_err());
        let short = [1.0];
        let long = [1.0, 2.0];
        let mut columns: Vec<&[f64]> = vec![&long; 8];
        columns[3] = &short;
        assert!(unmixer.apply(&columns).is_err());
    }

    #[test]
    fn a_model_in_another_detector_order_gives_the_same_outputs() {
        let model = AfModel::discover(&unstained(3000, 3), &AfOptions::default()).unwrap();
        let mut order: Vec<usize> = (0..8).collect();
        order.reverse();
        let reordered = AfModel::from_signatures(
            &order
                .iter()
                .map(|j| DETECTORS[*j].to_string())
                .collect::<Vec<_>>(),
            model
                .signatures()
                .iter()
                .map(|s| AfSignature {
                    signal: order.iter().map(|j| s.signal[*j]).collect(),
                    ..s.clone()
                })
                .collect(),
        )
        .unwrap();
        let a = AfUnmixer::new(&stains(), &model, &DETECTORS).unwrap();
        let b = AfUnmixer::new(&stains(), &reordered, &DETECTORS).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.column_key(0, ValueType::F32), b.column_key(0, ValueType::F32));
        assert_ne!(a.column_key(0, ValueType::F32), a.column_key(1, ValueType::F32));
        assert_ne!(a.column_key(0, ValueType::F32), a.column_key(0, ValueType::F64));
        assert_eq!(a.column_key(4, ValueType::F32), None);
    }

    #[test]
    fn detector_weights_are_used_as_in_a_plain_unmixer() {
        let model = AfModel::discover(
            &unstained(3000, 3),
            &AfOptions {
                max_signatures: 1,
                ..AfOptions::default()
            },
        )
        .unwrap();
        let weights = vec![1.0, 0.5, 2.0, 1.5, 1.0, 0.25, 3.0, 1.0];
        let mut weighted = stains();
        weighted.set_weights(Some(weights.clone())).unwrap();
        let per_cell = AfUnmixer::new(&weighted, &model, &DETECTORS).unwrap();
        let mut values = STAINS.concat();
        values.extend_from_slice(&model.signatures()[0].signal);
        let mut with_row = SpilloverMatrix::spectral(
            "with a row",
            vec![Output::new("V3-A"), Output::new("B3-A"), Output::new("V1-A")],
            names(&DETECTORS),
            values,
        )
        .unwrap();
        with_row.set_weights(Some(weights)).unwrap();
        let by_row = Unmixer::new(&with_row, &DETECTORS).unwrap();
        let (raw, _, _) = events(2000, 17, true);
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        let (got, want) = (per_cell.apply(&columns).unwrap(), by_row.apply(&columns).unwrap());
        for event in 0..2000 {
            for output in 0..3 {
                let (g, w) = (got[output][event], want[output][event]);
                assert!(
                    (g - w).abs() <= 1e-9 * w.abs().max(1.0),
                    "output {output}: {g} against {w}"
                );
            }
        }
    }
}
