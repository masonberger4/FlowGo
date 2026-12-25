//! Which cell line each sample of a plate holds, for the live gate and for
//! the single cells of samples with few events.
//!
//! Cell lines take up different amounts of a viability dye, so
//! `gates.auto.plate` gives each one that shows a gap between live and dead
//! cells a line of its own ([`flowgo_gate::auto_gate_kinds`]). What a well
//! holds comes from the plate map ([`crate::platemap`]): the column is found
//! by its name, or named by the person, or left out for one line for all.
//!
//! Dyed cells count as dead, so a cell line that took up the dye as a whole
//! has hardly any live cells left. That is one fact about the line and is
//! said once ([`LiveNote`](crate::auto_record::LiveNote)), not as a mark on each of its samples.

use std::collections::{BTreeMap, BTreeSet};

use flowgo_gate::{AutoFit, Check, OWN_FIT_EVENTS, Placement};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::live_elsewhere::Elsewhere;
use crate::platemap::label_names;
use crate::session::Session;

/// Names a column of cell lines goes by, letters only and in lower case,
/// the likeliest first.
const NAMES: [&str; 10] = [
    "cellline",
    "celllines",
    "celllinename",
    "line",
    "cells",
    "cell",
    "celltype",
    "celltypes",
    "cellname",
    "kindofcells",
];

/// The fewest samples of a cell line that are spoken of as a line.
const LINE_SAMPLES: usize = 3;
/// The share of a line's samples a note must hold for, and the share where
/// nothing says that the samples hold the same cells.
const OF_A_LINE: f64 = 0.5;
const OF_ALL: f64 = 0.9;
/// With fewer live cells than this a sample of a dyed line keeps a mark: the
/// median of 50 cells is easily off by a tenth. FlowGo's own limit.
const FEW_LIVE: u64 = 50;
/// A line whose live gate keeps less than this many percent is nearly all
/// dyed.
const NEARLY_ALL: f64 = 10.0;

/// The arguments of `gates.auto.lines`.
#[derive(Debug, Clone, Deserialize)]
pub struct LineArgs {
    /// The samples to gate.
    pub samples: Vec<u64>,
}

/// A column of the plate map that can say which cells a well holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineColumn {
    /// Its name.
    pub name: String,
    /// How many different values the samples have in it.
    pub values: usize,
    /// How many of the samples have a value.
    pub samples: usize,
}

/// The reply of `gates.auto.lines`: what the plate map has to tell cell
/// lines apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineColumns {
    /// The column FlowGo takes when none is named: the one called Cell line
    /// or the like.
    pub usual: Option<String>,
    /// Every column the samples have a value in.
    pub columns: Vec<LineColumn>,
}

/// What the live gates of one cell line follow.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LiveLineRow {
    /// The cell line, as the plate map writes it.
    pub value: String,
    /// How many samples hold it.
    pub samples: usize,
    /// Whether it shows a gap of its own. The others follow the gap of all
    /// the samples together.
    pub own: bool,
    /// What the live gate keeps in the middle one of its samples, in percent.
    pub kept_percent: f64,
}

/// Where the live gates of a plate took their lines from.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LiveLines {
    /// The column of the plate map that told the cell lines apart. `None`
    /// when no column was used: there is one line for all.
    pub column: Option<String>,
    /// Whether that was asked for. Otherwise no column was found.
    pub asked: bool,
    /// The columns there are, when none of them was used.
    pub columns: Vec<String>,
    /// The cell lines, in alphabetical order.
    pub lines: Vec<LiveLineRow>,
    /// Samples without a value in that column.
    pub unnamed: usize,
    /// What there is to say of whole cell lines, each in a sentence or two:
    /// that nearly all of their cells took up the dye, or that nothing shows
    /// whether they did. Their samples are not marked for it. Also the advice
    /// to unmix first.
    pub notes: Vec<String>,
    /// Samples outside those gated that said where the line goes.
    pub elsewhere: Option<Elsewhere>,
}

/// What a sample's live gate is told besides its own check.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Said {
    /// The note on its cell line.
    pub(crate) note: Option<String>,
    /// Whether that note says what the gate's check would.
    pub(crate) covers: bool,
    /// Why the sample is worth a look nevertheless.
    pub(crate) doubt: Option<String>,
}

/// The cell line of a sample, as a gate's record keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LineOf {
    /// The column of the plate map.
    pub(crate) column: String,
    /// What it says of the sample.
    pub(crate) value: String,
    /// Whether the gate is that of this cell line, not the plate's.
    pub(crate) own: bool,
}

/// The few samples that placed the live gates of a whole plate, as a gate's
/// record keeps them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FewOf {
    /// How many they are.
    pub(crate) samples: usize,
    /// The cell line they hold, when it is one line that shows the gap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cells: Option<String>,
}

impl FewOf {
    /// Who they are: "the 8 samples of Line A".
    pub(crate) fn who(&self) -> String {
        match &self.cells {
            Some(cells) => format!("the {} samples of {cells}", self.samples),
            None => format!("the {} samples that show one clearly", self.samples),
        }
    }

    /// What is said once of the `of` samples gated together.
    fn note(&self, of: usize) -> String {
        let who = match &self.cells {
            Some(cells) => format!("Of these {of} samples, only the {} of {cells} show", self.samples),
            None => format!("Only {} of these {of} samples show", self.samples),
        };
        format!(
            "{who} live and dead cells clearly apart. Their gap places the live gates of the others too. Other cells may glow or take up the dye somewhat more or less, so the share of live cells is less exact there."
        )
    }
}

/// The cell lines of the samples to gate.
#[derive(Debug, Clone, Default)]
pub(crate) struct CellLines {
    found: LiveLines,
    /// The values, by their number.
    values: Vec<String>,
    /// The number of each sample's value.
    of: BTreeMap<u64, usize>,
    /// What the gates of each value keep, and whether the line was its own.
    seen: BTreeMap<usize, (Vec<f64>, bool)>,
    /// Whether unmixing has been advised.
    advised: bool,
}

/// The labels of a sample by the name of their column in lower case.
type Labels = BTreeMap<String, String>;
/// The labels of each sample, and the columns there are.
type Held = (Vec<(u64, Labels)>, Vec<LineColumn>);

fn letters(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The column called Cell line or the like.
fn usual(columns: &[LineColumn]) -> Option<String> {
    NAMES.iter().find_map(|name| {
        let column = columns.iter().find(|column| letters(&column.name) == *name)?;
        Some(column.name.clone())
    })
}

/// The columns the samples have a value in.
fn columns(labels: &[(u64, Labels)], names: Vec<String>) -> Vec<LineColumn> {
    names
        .into_iter()
        .filter_map(|name| {
            let key = name.to_lowercase();
            let held: Vec<String> = labels
                .iter()
                .filter_map(|(_, labels)| labels.get(&key))
                .map(|value| value.to_lowercase())
                .collect();
            let samples = held.len();
            let values = held.into_iter().collect::<BTreeSet<_>>().len();
            (samples > 0).then_some(LineColumn {
                name,
                values,
                samples,
            })
        })
        .collect()
}

impl Session {
    /// The columns of the plate map that can tell cell lines apart.
    pub fn live_line_columns(&self, arguments: &LineArgs) -> Result<LineColumns, AppError> {
        let (_, columns) = self.line_labels(&arguments.samples)?;
        Ok(LineColumns {
            usual: usual(&columns),
            columns,
        })
    }

    fn line_labels(&self, samples: &[u64]) -> Result<Held, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let held: Vec<(u64, BTreeMap<String, String>)> = samples
            .iter()
            .filter_map(|id| Some((*id, open.samples.get(id)?.labels())))
            .collect();
        let names = label_names(held.iter().flat_map(|(_, labels)| labels.keys()));
        let labels: Vec<(u64, Labels)> = held
            .into_iter()
            .map(|(id, labels)| {
                let labels = labels.into_iter().filter_map(|(name, value)| {
                    let value = value.trim();
                    (!value.is_empty()).then(|| (name.to_lowercase(), value.to_owned()))
                });
                (id, labels.collect())
            })
            .collect();
        let columns = columns(&labels, names);
        Ok((labels, columns))
    }

    /// Which cell line each sample holds. `asked` is the column to go by,
    /// empty for one line for all; without it the usual one is looked for.
    pub(crate) fn cell_lines(&self, samples: &[u64], asked: Option<&str>) -> Result<CellLines, AppError> {
        let (labels, columns) = self.line_labels(samples)?;
        let names = || {
            columns
                .iter()
                .map(|column| column.name.clone())
                .collect::<Vec<_>>()
        };
        let column = match asked.map(str::trim) {
            Some("") => None,
            Some(asked) => {
                let same = |column: &&LineColumn| column.name.to_lowercase() == asked.to_lowercase();
                let found = columns.iter().find(same).ok_or_else(|| {
                    AppError::invalid(if columns.is_empty() {
                        format!("These samples have no column {asked}: no plate map says what they hold.")
                    } else {
                        format!(
                            "The plate map of these samples has no column {asked}. It has {}.",
                            names().join(", ")
                        )
                    })
                })?;
                Some(found.name.clone())
            }
            None => usual(&columns),
        };
        let mut lines = CellLines::default();
        lines.found.asked = asked.is_some();
        let Some(column) = column else {
            lines.found.columns = names();
            return Ok(lines);
        };
        let key = column.to_lowercase();
        let mut numbers: BTreeMap<String, usize> = BTreeMap::new();
        for (id, labels) in &labels {
            let Some(value) = labels.get(&key) else {
                continue;
            };
            let number = *numbers.entry(value.to_lowercase()).or_insert_with(|| {
                lines.values.push(value.clone());
                lines.values.len() - 1
            });
            lines.of.insert(*id, number);
        }
        lines.found.column = Some(column);
        Ok(lines)
    }
}

impl CellLines {
    /// The number of a sample's cell line, for the fit.
    pub(crate) fn kind(&self, sample: u64) -> Option<usize> {
        self.of.get(&sample).copied()
    }

    /// Takes note of a live gate that was placed, and gives what its record
    /// keeps of the cell line.
    pub(crate) fn placed(&mut self, sample: u64, fit: &AutoFit) -> Option<LineOf> {
        let column = self.found.column.clone()?;
        let Some(kind) = self.kind(sample) else {
            self.found.unnamed += 1;
            return None;
        };
        let own = fit
            .line
            .is_some_and(|line| line.of_kind || line.few.is_some_and(|few| few.kind == Some(kind)));
        let (kept, any_own) = self.seen.entry(kind).or_default();
        kept.push(100.0 * fit.inside_events as f64 / fit.parent_events.max(1) as f64);
        *any_own |= own;
        Some(LineOf {
            column,
            value: self.values[kind].clone(),
            own,
        })
    }

    /// The few samples whose gap placed the live gates of all of them, when it
    /// did, as the record of such a gate keeps them.
    pub(crate) fn few(&self, fit: &AutoFit) -> Option<FewOf> {
        let few = fit.line?.few?;
        Some(FewOf {
            samples: few.samples,
            cells: few.kind.and_then(|kind| self.values.get(kind)).cloned(),
        })
    }

    /// What the record of a single cells gate keeps of the cell line whose
    /// samples lent it to this one.
    pub(crate) fn lent_to(&self, sample: u64) -> Option<LineOf> {
        Some(LineOf {
            column: self.found.column.clone()?,
            value: self.values[self.kind(sample)?].clone(),
            own: true,
        })
    }

    /// Looks at the live gates of samples that were fitted together, and says
    /// of each cell line as a whole what holds for nearly all of it.
    pub(crate) fn judge(&mut self, fits: &[(u64, AutoFit)]) -> Vec<Said> {
        let mut said = vec![Said::default(); fits.len()];
        let mut lines: BTreeMap<Option<usize>, Vec<usize>> = BTreeMap::new();
        for (at, (sample, _)) in fits.iter().enumerate() {
            let kind = self.kind(*sample);
            if kind.is_some() || self.found.column.is_none() {
                lines.entry(kind).or_default().push(at);
            }
        }
        if let Some(few) = fits.iter().find_map(|(_, fit)| self.few(fit)) {
            self.found.notes.push(few.note(fits.len()));
        }
        // Samples that part live from dead cells, though too few to go by.
        let apart = fits.iter().any(|(_, fit)| {
            fit.placement == Placement::Valley && !fit.pooled && fit.parent_events >= OWN_FIT_EVENTS
        });
        for (kind, members) in lines {
            let (cells, least) = match kind {
                Some(kind) => (format!("cells of {}", self.values[kind]), OF_A_LINE),
                None => ("cells of these samples".to_owned(), OF_ALL),
            };
            let of: Vec<&AutoFit> = members.iter().map(|&at| &fits[at].1).collect();
            let Some((note, unsettled)) = note_on(&cells, least, &of, apart) else {
                continue;
            };
            for at in members {
                let fit = &fits[at].1;
                let few = !unsettled && fit.inside_events < FEW_LIVE;
                said[at] = Said {
                    note: Some(note.clone()),
                    covers: fit
                        .check
                        .is_some_and(|check| is_one_group(check) == unsettled && (unsettled || dyed(fit))),
                    // Without the count, so that such samples are listed as one group.
                    doubt: few.then(|| {
                        format!(
                            "Under {FEW_LIVE} live cells are left, too few for a median to rely on. The others took up the dye."
                        )
                    }),
                };
            }
            self.found.notes.push(note);
        }
        said
    }

    /// Says once that live gates on `detector`, one of an instrument whose
    /// files are still to be unmixed, part several cell lines less well.
    pub(crate) fn on_raw_detector(&mut self, detector: &str) {
        if self.values.len() < 2 || self.advised {
            return;
        }
        self.advised = true;
        self.found.notes.push(format!(
            "The live gate is on {detector}, a detector that has not been unmixed. Cell lines differ in the light of their own that adds to it, so with {} of them live and dead cells are usually told apart better on the unmixed dye. If you can, unmix these samples and gate them again.",
            self.values.len()
        ));
    }

    /// Takes note of samples outside those gated that placed the line.
    pub(crate) fn settled_by(&mut self, elsewhere: Elsewhere) {
        self.found.notes.push(elsewhere.sentence());
        self.found.elsewhere = Some(elsewhere);
    }

    /// What the reply says of the cell lines.
    pub(crate) fn report(self) -> LiveLines {
        let CellLines {
            mut found,
            values,
            seen,
            ..
        } = self;
        found.lines = seen
            .into_iter()
            .map(|(kind, (mut kept, own))| {
                kept.sort_unstable_by(f64::total_cmp);
                LiveLineRow {
                    value: values[kind].clone(),
                    samples: kept.len(),
                    own,
                    kept_percent: (10.0 * kept[kept.len() / 2]).round() / 10.0,
                }
            })
            .collect();
        found.lines.sort_by_key(|line| line.value.to_lowercase());
        found
    }
}

fn is_one_group(check: Check) -> bool {
    check == Check::OneGroup
}

/// Whether most cells of a sample took up the dye, or lie so close to those
/// that did that the gate leaves them out.
fn dyed(fit: &AutoFit) -> bool {
    2 * fit.inside_events < fit.parent_events
        && matches!(
            fit.check,
            Some(Check::MostlyDyed | Check::DyedLookDead { .. } | Check::KeepsSmall { .. } | Check::Between)
        )
}

/// What holds for over `least` of the live gates of one kind of cells, in
/// words, and whether it is that nothing shows if the cells took up the dye.
/// `apart` says whether a sample gated with them parts live from dead cells.
fn note_on(cells: &str, least: f64, fits: &[&AutoFit], apart: bool) -> Option<(String, bool)> {
    let judged: Vec<&AutoFit> = fits
        .iter()
        .copied()
        .filter(|fit| !fit.pooled && fit.parent_events >= OWN_FIT_EVENTS)
        .collect();
    let holds = |count: usize| judged.len() >= LINE_SAMPLES && count as f64 > least * judged.len() as f64;
    let count = |test: &dyn Fn(&AutoFit) -> bool| judged.iter().filter(|fit| test(fit)).count();
    if holds(count(&|fit| fit.check.is_some_and(is_one_group))) {
        let shown = if apart {
            "too few of the samples gated with them show"
        } else {
            "no sample shows"
        };
        return Some((
            format!(
                "All {cells} lie in one group on the dye, and {shown} live and dead cells apart, so nothing tells whether that group took up the dye. It is kept as live. To settle it, add samples recorded with the same settings that are unstained or hold both live and dead cells, and gate again."
            ),
            true,
        ));
    }
    if !holds(count(&dyed)) {
        return None;
    }
    let mut kept: Vec<f64> = judged
        .iter()
        .map(|fit| 100.0 * fit.inside_events as f64 / fit.parent_events as f64)
        .collect();
    kept.sort_unstable_by(f64::total_cmp);
    let mut live: Vec<u64> = judged.iter().map(|fit| fit.inside_events).collect();
    live.sort_unstable();
    let kept = kept[kept.len() / 2];
    let mut note = format!(
        "{} {cells} took up the dye and count as dead. The live gate keeps {} of them: {} live cells a sample ({} to {}).",
        if kept < NEARLY_ALL { "Nearly all" } else { "Most" },
        if kept < 0.5 {
            "under 1%".to_owned()
        } else {
            format!("{kept:.0}%")
        },
        live[live.len() / 2],
        live[0],
        live[live.len() - 1],
    );
    let of = judged.len();
    let close = count(&|fit| dyed(fit) && fit.check == Some(Check::Between));
    if close > 0 {
        note.push_str(&format!(
            " In {close} of {of} samples the dyed cells lie close to the line, so how many are left is less certain."
        ));
    }
    let small = count(&|fit| dyed(fit) && matches!(fit.check, Some(Check::KeepsSmall { .. })));
    if small > 0 {
        note.push_str(&format!(
            " In {small} of {of} samples the cells kept are so much smaller than the others that they may be debris."
        ));
    }
    Some((note, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_column_of_cell_lines_is_found_by_name() {
        let column = |name: &str| LineColumn {
            name: name.to_owned(),
            values: 2,
            samples: 8,
        };
        let found = |names: &[&str]| usual(&names.iter().map(|name| column(name)).collect::<Vec<_>>());
        assert_eq!(found(&["Cells", "Cell line", "Stain"]).unwrap(), "Cell line");
        assert_eq!(found(&["Dose", "CELL_TYPE"]).unwrap(), "CELL_TYPE");
        assert_eq!(found(&["Stain", "Cells per well"]), None);
        assert_eq!(found(&[]), None);
    }
}
