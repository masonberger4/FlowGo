//! Which cell line each sample of a plate holds, for the live gate.
//!
//! Cell lines take up different amounts of a viability dye, so
//! `gates.auto.plate` gives each one that shows a gap between live and dead
//! cells a line of its own ([`flowgo_gate::auto_gate_kinds`]). What a well
//! holds comes from the plate map ([`crate::platemap`]): the column is found
//! by its name, or named by the person, or left out for one line for all.

use std::collections::{BTreeMap, BTreeSet};

use flowgo_gate::AutoFit;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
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
}

/// The cell line of a sample, as a gate's record keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LineOf {
    /// The column of the plate map.
    pub(crate) column: String,
    /// What it says of the sample.
    pub(crate) value: String,
    /// Whether the line is that of this cell line, not the plate's.
    pub(crate) own: bool,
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
        let own = fit.line.is_some_and(|line| line.of_kind);
        let (kept, any_own) = self.seen.entry(kind).or_default();
        kept.push(100.0 * fit.inside_events as f64 / fit.parent_events.max(1) as f64);
        *any_own |= own;
        Some(LineOf {
            column,
            value: self.values[kind].clone(),
            own,
        })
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
