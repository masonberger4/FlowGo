//! Results that rest on cells too bright for the instrument.
//!
//! A clipped pulse reads too low, by an amount nobody knows. A median does
//! not mind that as long as such cells read above it: they would be above it
//! with their true light too. Once they reach the middle, it is only a lower
//! limit. So every statistic of a stain gets the share of its population
//! that is off scale, and whether it could move if those cells were read
//! right.
//!
//! What clipped a cell is the stain that sends most of the light to the
//! detectors it is off scale in, by the cell's own unmixed values. That stain
//! reads too low. The others can come out wrong in either direction, as the
//! viability dye does (see [`crate::off_scale`]). The dye's own statistics
//! are not judged: nobody reads a result from them.
//!
//! The limits below are FlowGo's own.

use std::collections::BTreeMap;

use flowgo_comp::{SpilloverMatrix, is_autofluorescence};
use flowgo_gate::{EventMask, EventSource, ParameterId, StatRequest, Statistic};
use flowgo_table::{Cell, TableError, TableSink};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::auto::viability;
use crate::doubtful::{FEW_EVENTS, stains};
use crate::error::AppError;
use crate::gating::StatSpec;
use crate::off_scale::{each_block, tops};
use crate::session::Session;

/// The share of a population, in percent, from which on cells off scale are
/// mentioned beside its statistics.
pub(crate) const WORTH_SAYING: f64 = 20.0;
/// How far a percentile's place among the cells may be out, as a share of
/// the smaller side: the median may be the 40th to 60th percentile.
const PLACE: f64 = 0.2;
/// The share of a mean's light that may come from cells off scale.
const LIGHT: f64 = 0.1;

/// Which way a number can be off because of cells off scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    /// The true number is this or more.
    AtLeast,
    /// The true number is this or less.
    AtMost,
    /// It can be off either way.
    Unsure,
}

impl Limit {
    /// The sign before a number. The interface has the same (`limitSign` in
    /// app/src/state/offScale.ts).
    pub(crate) fn sign(self) -> &'static str {
        match self {
            Limit::AtLeast => "≥",
            Limit::AtMost => "≤",
            Limit::Unsure => "~",
        }
    }

    /// The limit in words, for a column of a file.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Limit::AtLeast => "at least",
            Limit::AtMost => "at most",
            Limit::Unsure => "unsure",
        }
    }

    /// The limit of a number made of several, such as a mean.
    pub(crate) fn both(a: Option<Limit>, b: Option<Limit>) -> Option<Limit> {
        match (a, b) {
            (Some(a), Some(b)) if a != b => Some(Limit::Unsure),
            (a, b) => a.or(b),
        }
    }

    /// The limit of a difference from this number, or of a positive number
    /// divided by it.
    pub(crate) fn turned(self) -> Limit {
        match self {
            Limit::AtLeast => Limit::AtMost,
            Limit::AtMost => Limit::AtLeast,
            Limit::Unsure => Limit::Unsure,
        }
    }
}

/// How far a statistic rests on cells off scale.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OffScaleShare {
    /// The cells of the population that are off scale, in percent.
    pub percent: f64,
    /// Which way the statistic can be off, when it can by much.
    pub limit: Option<Limit>,
}

impl OffScaleShare {
    /// Whether to mention it.
    pub(crate) fn worth_saying(&self) -> bool {
        self.limit.is_some() || self.percent >= WORTH_SAYING
    }

    /// What to know of the statistic, in a sentence.
    pub(crate) fn sentence(&self) -> String {
        let share = format!("{:.0}% of the cells are off the instrument's scale", self.percent);
        match self.limit {
            Some(Limit::AtLeast) => {
                format!("{share} and read too low, so the true value is this or higher.")
            }
            Some(Limit::AtMost) => format!("{share}, so the true value is this or lower."),
            Some(Limit::Unsure) => {
                format!("{share} in the light of other stains, so the value can be off either way.")
            }
            None => format!(
                "{share}. They read above this value and would with their true light too, so it holds as long as they belong in the population."
            ),
        }
    }
}

/// The cells of a population that are off scale, for one parameter.
struct Off<'a> {
    /// The values of the population's cells, and whether each is off scale:
    /// nothing, by its own stain, or by another.
    cells: &'a [(f64, Kind)],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    OnScale,
    Own,
    Other,
}

impl Off<'_> {
    /// How far a statistic of these cells rests on those off scale.
    fn judged(&self, statistic: Statistic) -> OffScaleShare {
        let all = self.cells.len() as f64;
        let count = |wanted: Kind| self.cells.iter().filter(|(_, kind)| *kind == wanted).count() as f64;
        let (own, other) = (count(Kind::Own), count(Kind::Other));
        let percent = 100.0 * (own + other) / all.max(1.0);
        let limit = match statistic {
            _ if own + other == 0.0 => None,
            Statistic::Median(_) => self.at(0.5, own, other),
            Statistic::Percentile(_, at) => self.at(at / 100.0, own, other),
            Statistic::Mean(_) => {
                let light = |wanted: &[Kind]| -> f64 {
                    let cells = self.cells.iter().filter(|(_, kind)| wanted.contains(kind));
                    cells.map(|(value, _)| value.abs()).sum()
                };
                let part = LIGHT * light(&[Kind::OnScale, Kind::Own, Kind::Other]);
                limit(light(&[Kind::Own]) >= part, light(&[Kind::Other]) >= part)
            }
            _ => {
                let part = WORTH_SAYING / 100.0 * all;
                limit(own >= part, other >= part)
            }
        };
        OffScaleShare { percent, limit }
    }

    /// The limit of a percentile. Its cells of the stain's own can only be
    /// brighter than they read, so those above it do not move it. The others
    /// can be anywhere.
    fn at(&self, share: f64, own: f64, other: f64) -> Option<Limit> {
        let all = self.cells.len() as f64;
        let may_be_out = (PLACE * share.min(1.0 - share) * all).max(1.0);
        let mut values: Vec<f64> = self.cells.iter().map(|(value, _)| *value).collect();
        let place = (share * (all - 1.0)).round() as usize;
        let value = *values.select_nth_unstable_by(place, f64::total_cmp).1;
        let below = |(cell, kind): &&(f64, Kind)| *kind == Kind::Own && *cell <= value;
        let below = self.cells.iter().filter(below).count() as f64;
        // With so many off scale, the place itself is among them.
        let among = own > (1.0 - share) * all;
        limit(among || below > may_be_out, other > may_be_out)
    }
}

fn limit(own: bool, other: bool) -> Option<Limit> {
    match (own, other) {
        (_, true) => Some(Limit::Unsure),
        (true, false) => Some(Limit::AtLeast),
        (false, false) => None,
    }
}

/// Whether a statistic says how bright cells are.
fn judges(statistic: Statistic) -> Option<ParameterId> {
    match statistic {
        Statistic::Median(p)
        | Statistic::Percentile(p, _)
        | Statistic::Mean(p)
        | Statistic::GeometricMean(p) => Some(p),
        _ => None,
    }
}

/// The detectors a parameter is made from. None for one that no light says
/// anything about, and for a viability dye.
fn detectors(
    sample: &Sampled,
    matrix: Option<&SpilloverMatrix>,
    parameter: ParameterId,
) -> Option<Vec<ParameterId>> {
    let named = |name: &str| viability(name);
    if named(&sample.names[parameter]) || sample.described(parameter).0.is_some_and(named) {
        return None;
    }
    let Some(output) = parameter.checked_sub(sample.file_parameters()) else {
        let name = sample.names[parameter].to_ascii_uppercase();
        let light = (name.ends_with("-A") || name.ends_with("-H"))
            && !["FS", "SS"].iter().any(|scatter| name.starts_with(scatter));
        return light.then(|| vec![parameter]);
    };
    let matrix = matrix.filter(|matrix| output < matrix.outputs().len())?;
    matrix
        .detectors()
        .iter()
        .map(|name| sample.position(name))
        .collect()
}

/// A cell off scale somewhere.
struct OffCell {
    event: usize,
    /// The detectors it is off scale in.
    detectors: Vec<ParameterId>,
    /// The stain that sends most of the light to them, for an unmixed
    /// sample.
    stain: Option<ParameterId>,
}

impl OffCell {
    /// Whether what clipped the cell is the light a parameter measures. A
    /// detector's own value is what was clipped.
    fn kind(&self, sample: &Sampled, parameter: ParameterId) -> Kind {
        if parameter < sample.file_parameters() || self.stain == Some(parameter) {
            Kind::Own
        } else {
            Kind::Other
        }
    }
}

/// The events of a sample that are off scale for one parameter.
pub(crate) struct OffEvents {
    /// Clipped by its own light: brighter than they read.
    pub(crate) own: EventMask,
    /// Clipped by another stain's: what they read says nothing.
    pub(crate) other: EventMask,
}

impl Session {
    /// The matrix a sample is unmixed with.
    fn unmixed_with(&self, sample: &Sampled) -> Result<Option<SpilloverMatrix>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(open
            .model
            .matrix_of(&sample.key)
            .filter(|_| sample.unmixer.is_some())
            .and_then(|id| open.model.matrix(id))
            .cloned())
    }

    /// The events off scale for a parameter. None when there are none, or
    /// the parameter is not one that is judged.
    pub(crate) fn events_off_scale(
        &self,
        sample: &Sampled,
        parameter: ParameterId,
    ) -> Result<Option<OffEvents>, AppError> {
        let matrix = self.unmixed_with(sample)?;
        let Some(detectors) = detectors(sample, matrix.as_ref(), parameter) else {
            return Ok(None);
        };
        let cells = self.off_cells(sample, matrix.as_ref(), detectors)?;
        if cells.is_empty() {
            return Ok(None);
        }
        let events = usize::try_from(self.source(sample, &[parameter])?.event_count()).unwrap_or(usize::MAX);
        let (mut own, mut other) = (EventMask::new(events), EventMask::new(events));
        for cell in &cells {
            match cell.kind(sample, parameter) {
                Kind::Own => own.insert(cell.event),
                _ => other.insert(cell.event),
            };
        }
        Ok(Some(OffEvents { own, other }))
    }

    /// The cells of a whole sample that are off scale in one of these
    /// detectors.
    fn off_cells(
        &self,
        sample: &Sampled,
        matrix: Option<&SpilloverMatrix>,
        detectors: impl IntoIterator<Item = ParameterId>,
    ) -> Result<Vec<OffCell>, AppError> {
        // Where each detector shows that it is off scale.
        let mut looked: Vec<(ParameterId, ParameterId, f64)> = Vec::new();
        for detector in detectors {
            if !looked.iter().any(|(other, _, _)| *other == detector) {
                looked.extend(tops(sample, detector).map(|(at, limit)| (detector, at, limit)));
            }
        }
        let positions: Vec<ParameterId> = looked.iter().map(|(_, at, _)| *at).collect();
        let mut source = self.source(sample, &positions)?;
        let mut off: Vec<OffCell> = Vec::new();
        each_block(&mut source, &positions, |first, columns| {
            let len = columns.first().map_or(0, |column| column.len());
            let mut any = vec![false; len];
            for (column, (_, _, limit)) in columns.iter().zip(&looked) {
                for (any, value) in any.iter_mut().zip(*column) {
                    *any |= value >= limit;
                }
            }
            for at in (0..len).filter(|at| any[*at]) {
                let mut detectors: Vec<ParameterId> = columns
                    .iter()
                    .zip(&looked)
                    .filter(|(column, (_, _, limit))| column[at] >= *limit)
                    .map(|(_, (detector, _, _))| *detector)
                    .collect();
                detectors.dedup();
                off.push(OffCell {
                    event: first + at,
                    detectors,
                    stain: None,
                });
            }
        })?;
        if let Some(matrix) = matrix.filter(|_| !off.is_empty()) {
            self.find_stains(sample, matrix, &mut off)?;
        }
        Ok(off)
    }

    /// How far each of these statistics rests on cells off the instrument's
    /// scale. Nothing for a statistic that does not say how bright cells
    /// are, and for a parameter that is no detector's and no stain's.
    pub(crate) fn off_scale_shares(
        &self,
        sample: &Sampled,
        requests: &[StatRequest],
    ) -> Result<Vec<Option<OffScaleShare>>, AppError> {
        let matrix = self.unmixed_with(sample)?;
        let mut made_of: BTreeMap<ParameterId, Vec<ParameterId>> = BTreeMap::new();
        for parameter in requests.iter().filter_map(|request| judges(request.statistic)) {
            if let Some(detectors) = detectors(sample, matrix.as_ref(), parameter) {
                made_of.entry(parameter).or_insert(detectors);
            }
        }
        let mut shares = vec![None; requests.len()];
        if made_of.is_empty() {
            return Ok(shares);
        }
        let wanted: Vec<ParameterId> = made_of.keys().copied().collect();
        let (held, mut source) = self.evaluate(sample, &wanted)?;
        let off = self.off_cells(sample, matrix.as_ref(), made_of.values().flatten().copied())?;

        let events = usize::try_from(source.event_count()).unwrap_or(usize::MAX);
        let everything = EventMask::full(events);
        // The values of a parameter, read once for all its statistics.
        let mut read: Option<(ParameterId, Vec<f64>)> = None;
        for (share, request) in shares.iter_mut().zip(requests) {
            let Some(parameter) = judges(request.statistic) else {
                continue;
            };
            let Some(detectors) = made_of.get(&parameter) else {
                continue;
            };
            let mask = match request.population {
                Some(id) => match held.mask(id) {
                    Some(mask) => mask,
                    None => continue,
                },
                None => &everything,
            };
            if mask.count() == 0 {
                continue;
            }
            let kinds: BTreeMap<usize, Kind> = off
                .iter()
                .filter(|cell| mask.contains(cell.event))
                .filter(|cell| cell.detectors.iter().any(|detector| detectors.contains(detector)))
                .map(|cell| (cell.event, cell.kind(sample, parameter)))
                .collect();
            if kinds.is_empty() {
                *share = Some(OffScaleShare {
                    percent: 0.0,
                    limit: None,
                });
                continue;
            }
            if read.as_ref().is_none_or(|(other, _)| *other != parameter) {
                let mut values = Vec::with_capacity(events);
                each_block(&mut source, &[parameter], |_, columns| {
                    values.extend_from_slice(columns[0]);
                })?;
                read = Some((parameter, values));
            }
            let values = read.as_ref().map_or(&[][..], |(_, values)| values);
            let cells: Vec<(f64, Kind)> = mask
                .iter()
                .filter(|event| !values[*event].is_nan())
                .map(|event| (values[event], kinds.get(&event).copied().unwrap_or(Kind::OnScale)))
                .collect();
            if !cells.is_empty() {
                *share = Some(Off { cells: &cells }.judged(request.statistic));
            }
        }
        Ok(shares)
    }

    /// Finds the stain that clipped each of these cells.
    fn find_stains(
        &self,
        sample: &Sampled,
        matrix: &SpilloverMatrix,
        off: &mut [OffCell],
    ) -> Result<(), AppError> {
        let first = sample.file_parameters();
        let stains: Vec<usize> = (0..matrix.outputs().len())
            .filter(|output| !is_autofluorescence(&matrix.outputs()[*output]))
            .collect();
        let columns: Vec<ParameterId> = stains.iter().map(|output| first + output).collect();
        let at: Vec<Option<ParameterId>> = matrix
            .detectors()
            .iter()
            .map(|name| sample.position(name))
            .collect();
        let mut source = self.source(sample, &columns)?;
        let mut cells = off.iter_mut().peekable();
        each_block(&mut source, &columns, |begin, columns| {
            let end = begin + columns.first().map_or(0, |column| column.len());
            while let Some(cell) = cells.next_if(|cell| cell.event < end) {
                let clipped: Vec<usize> = (0..at.len())
                    .filter(|d| at[*d].is_some_and(|at| cell.detectors.contains(&at)))
                    .collect();
                let light = |of: usize| -> f64 {
                    let row = clipped
                        .iter()
                        .filter_map(|d| matrix.value(stains[of], *d))
                        .sum::<f64>();
                    columns[of][cell.event - begin] * row
                };
                cell.stain = (0..stains.len())
                    .max_by(|a, b| light(*a).total_cmp(&light(*b)))
                    .filter(|_| !clipped.is_empty())
                    .map(|of| first + stains[of]);
            }
        })
    }
}

/// Columns of a file that say how far those of a table rest on cells off
/// scale, put in as the rows go through to the file.
pub(crate) struct Beside<K: TableSink> {
    pub(crate) inner: K,
    /// Before which column of the table each goes, its header, and its cell
    /// in each row after the header. Rows past the last have an empty one.
    columns: Vec<(usize, String, Vec<Cell>)>,
    row: usize,
}

impl<K: TableSink> Beside<K> {
    /// `columns` are in the order of their places.
    pub(crate) fn new(inner: K, columns: Vec<(usize, String, Vec<Cell>)>) -> Beside<K> {
        Beside {
            inner,
            columns,
            row: 0,
        }
    }
}

impl<K: TableSink> TableSink for Beside<K> {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        let row = self.row;
        self.row += 1;
        if self.columns.is_empty() {
            return self.inner.write_row(cells);
        }
        let mut all = Vec::with_capacity(cells.len() + self.columns.len());
        let mut columns = self.columns.iter().peekable();
        for at in 0..=cells.len() {
            while let Some((_, header, values)) = columns.next_if(|(before, _, _)| *before == at) {
                all.push(match row.checked_sub(1) {
                    None => Cell::Text(header.clone()),
                    Some(row) => values.get(row).cloned().unwrap_or(Cell::Empty),
                });
            }
            all.extend(cells.get(at).cloned());
        }
        self.inner.write_row(&all)
    }

    fn finish(&mut self) -> Result<(), TableError> {
        self.inner.finish()
    }
}

/// A stain's median that rests on cells off scale.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RestingMedian {
    pub(crate) population: u64,
    pub(crate) stain: String,
    pub(crate) events: u64,
    pub(crate) median: Option<f64>,
    #[serde(flatten)]
    pub(crate) share: OffScaleShare,
}

/// The order to look at them: medians that can be off first, then by the
/// share of cells off scale. Those of few events go last.
pub(crate) fn order(a: &RestingMedian, b: &RestingMedian) -> std::cmp::Ordering {
    let rank = |of: &RestingMedian| (of.events < FEW_EVENTS, of.share.limit.is_none());
    rank(a)
        .cmp(&rank(b))
        .then(b.share.percent.total_cmp(&a.share.percent))
}

impl Session {
    /// The medians of the stains in these populations of a sample that rest
    /// on cells off scale.
    pub(crate) fn resting_medians(
        &self,
        sample: &Sampled,
        populations: &[(u64, u64)],
    ) -> Result<Vec<RestingMedian>, AppError> {
        let stains = stains(sample);
        let (mut specs, mut found) = (Vec::new(), Vec::new());
        for (population, events) in populations {
            for stain in &stains {
                specs.push(StatSpec {
                    population: Some(*population),
                    stat: "median".to_owned(),
                    parameter: Some(*stain),
                    percentile: None,
                    of: None,
                });
                let label = sample.described(*stain).0;
                found.push((
                    *population,
                    *events,
                    label.unwrap_or(&sample.names[*stain]).to_owned(),
                ));
            }
        }
        let (values, shares) = self.statistics_of(sample, &specs)?;
        let all = found.into_iter().zip(values).zip(shares);
        Ok(all
            .filter_map(|(((population, events, stain), median), share)| {
                Some(RestingMedian {
                    population,
                    stain,
                    events,
                    median,
                    share: share.filter(OffScaleShare::worth_saying)?,
                })
            })
            .collect())
    }
}

/// The text of a cell and what its mark says of it, for a reader of text.
pub(crate) fn marked_text(text: &str, mark: &CellMark) -> String {
    let sign = mark
        .limit
        .map(|limit| format!("{} ", limit.sign()))
        .unwrap_or_default();
    let share = mark.percent.map(|percent| format!(" ({percent:.0}% off scale)"));
    format!("{sign}{text}{}", share.unwrap_or_default())
}

/// What the columns are called.
pub(crate) const SHARE_HEADER: &str = "Off scale %";
pub(crate) const LIMIT_HEADER: &str = "Off scale limit";

/// A share as a cell of a file: a percentage as a number, to one digit.
pub(crate) fn share_cell(share: Option<&OffScaleShare>) -> Cell {
    share.map_or(Cell::Empty, |share| {
        let value = (10.0 * share.percent).round() / 10.0;
        Cell::Number {
            value,
            text: value.to_string(),
        }
    })
}

/// A limit as a cell of a file.
pub(crate) fn limit_cell(limit: Option<Limit>) -> Cell {
    limit.map_or(Cell::Empty, |limit| Cell::Text(limit.words().to_owned()))
}

/// The columns beside one statistic: its header, and the share of each row.
/// None when no row has anything worth saying.
pub(crate) fn beside(
    before: usize,
    header: &str,
    shares: &[Option<OffScaleShare>],
) -> Vec<(usize, String, Vec<Cell>)> {
    if !shares.iter().flatten().any(OffScaleShare::worth_saying) {
        return Vec::new();
    }
    columns(before, header, shares)
}

/// The columns beside one statistic, whatever they hold.
pub(crate) fn columns(
    before: usize,
    header: &str,
    shares: &[Option<OffScaleShare>],
) -> Vec<(usize, String, Vec<Cell>)> {
    let mut columns = vec![(
        before,
        format!("{header} | {SHARE_HEADER}"),
        shares.iter().map(|share| share_cell(share.as_ref())).collect(),
    )];
    if shares.iter().flatten().any(|share| share.limit.is_some()) {
        let limits = shares
            .iter()
            .map(|share| limit_cell(share.and_then(|share| share.limit)));
        columns.push((before, format!("{header} | {LIMIT_HEADER}"), limits.collect()));
    }
    columns
}

/// What a cell of a preview rests on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CellMark {
    /// The cell's position in the row.
    pub cell: usize,
    /// The cells off scale among those behind it, in percent. Nothing for a
    /// ratio to a control or a difference from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    /// Which way the number can be off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<Limit>,
    /// What to know of it, in a sentence.
    pub why: String,
}

/// What the marks of a preview mean, for a reader who sees them the first
/// time. Nothing without marks.
pub(crate) fn explain_marks<'m>(marks: impl Iterator<Item = &'m CellMark>) -> Option<String> {
    let limits: Vec<Option<Limit>> = marks.map(|mark| mark.limit).collect();
    if limits.is_empty() {
        return None;
    }
    let mut text = "Cells too bright for the instrument are off its scale and read too low.".to_owned();
    for (limit, says) in [
        (
            Limit::AtLeast,
            " ≥ marks a number whose true value is that or higher.",
        ),
        (Limit::AtMost, " ≤ marks one whose true value is that or lower."),
        (Limit::Unsure, " ~ marks one that can be off either way."),
    ] {
        if limits.contains(&Some(limit)) {
            text.push_str(says);
        }
    }
    if limits.contains(&None) {
        text.push_str(" A share without a sign: the number itself holds, as long as those cells belong in the population.");
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PE: ParameterId = 0;

    fn judged(on: &[f64], own: &[f64], other: &[f64], statistic: Statistic) -> OffScaleShare {
        let kinds = [(on, Kind::OnScale), (own, Kind::Own), (other, Kind::Other)];
        let cells: Vec<(f64, Kind)> = kinds
            .into_iter()
            .flat_map(|(values, kind)| values.iter().map(move |value| (*value, kind)))
            .collect();
        Off { cells: &cells }.judged(statistic)
    }

    #[test]
    fn a_median_is_a_lower_limit_once_it_falls_among_cells_off_scale() {
        let on: Vec<f64> = (0..60).map(f64::from).collect();
        let bright = [1_000.0; 200];
        let median = |own: usize| judged(&on, &bright[..own], &[], Statistic::Median(PE));
        // They are above the median whatever their true light is.
        assert_eq!(median(40).limit, None);
        assert!((median(40).percent - 40.0).abs() < 1e-9);
        assert_eq!(median(70).limit, Some(Limit::AtLeast));
        // Cells off scale that read below it could belong above it.
        let low = judged(&on, &[5.0; 20], &[], Statistic::Median(PE));
        assert_eq!(low.limit, Some(Limit::AtLeast));
        assert_eq!(judged(&on, &[5.0; 2], &[], Statistic::Median(PE)).limit, None);
    }

    #[test]
    fn cells_off_scale_in_another_stain_leave_a_median_unsure() {
        let on: Vec<f64> = (0..60).map(f64::from).collect();
        let other = |cells: usize| judged(&on, &[], &vec![1_000.0; cells], Statistic::Median(PE)).limit;
        assert_eq!(other(3), None);
        assert_eq!(other(20), Some(Limit::Unsure));
    }

    #[test]
    fn a_mean_goes_by_light_and_a_percentile_by_its_place() {
        let on = [100.0; 99];
        let mean = |own: &[f64]| judged(&on, own, &[], Statistic::Mean(PE)).limit;
        assert_eq!(mean(&[500.0]), None);
        assert_eq!(mean(&[50_000.0]), Some(Limit::AtLeast));
        let on: Vec<f64> = (0..95).map(f64::from).collect();
        let at = |percent| judged(&on, &[1_000.0; 5], &[], Statistic::Percentile(PE, percent)).limit;
        assert_eq!(at(90.0), None);
        assert_eq!(at(99.0), Some(Limit::AtLeast));
    }

    #[test]
    fn nothing_off_scale_says_nothing() {
        let share = judged(&[1.0, 2.0, 3.0], &[], &[], Statistic::Mean(PE));
        assert_eq!((share.percent, share.limit), (0.0, None));
        assert!(!share.worth_saying());
        assert!(beside(1, "PE", &[Some(share), None]).is_empty());
    }

    #[test]
    fn columns_go_beside_the_ones_they_are_about() {
        let share = |percent, limit| Some(OffScaleShare { percent, limit });
        let shares = [share(61.26, Some(Limit::AtLeast)), None, share(3.0, None)];
        let mut sink = Beside::new(flowgo_table::MemoryTable::default(), beside(2, "PE", &shares));
        for row in ["", "A1", "A2", "A3", "Mean"] {
            sink.write_row(&[row, "PE", "n"].map(|text| Cell::Text(text.into())))
                .unwrap();
        }
        let rows: Vec<String> = sink
            .inner
            .rows
            .iter()
            .map(|row| row.iter().map(Cell::text).collect::<Vec<_>>().join(";"))
            .collect();
        assert_eq!(
            rows,
            [
                ";PE;PE | Off scale %;PE | Off scale limit;n",
                "A1;PE;61.3;at least;n",
                "A2;PE;;;n",
                "A3;PE;3;;n",
                "Mean;PE;;;n",
            ]
        );
    }
}
