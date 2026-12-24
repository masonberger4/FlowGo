//! Computes a table one sample at a time and hands each row to a sink.

use flowgo_gate::{EventSource, GatingTree, PopulationId, Scales, StatRequest, Statistic};

use crate::definition::{ColumnDefinition, ColumnValue, StatisticKind, TableDefinition, ValueKind};
use crate::error::TableError;
use crate::format::{Cell, NumberStyle, show_number};
use crate::sink::TableSink;

/// One sample, as the table engine needs it.
pub struct SampleInput<'a, S: EventSource + ?Sized> {
    /// The sample's name, which labels its row.
    pub name: &'a str,
    /// The sample's populations.
    pub tree: &'a GatingTree,
    /// The sample's axis scales, for every parameter its gates and the
    /// table's statistics use.
    pub scales: &'a Scales,
    /// The names (`$PnN`) of the sample's parameters. A parameter's place in
    /// this list is its id in `tree`, `scales` and `source`.
    pub parameters: &'a [String],
    /// Looks up a keyword of the sample, for keyword columns.
    pub keywords: &'a dyn Fn(&str) -> Option<String>,
    /// The sample's events.
    pub source: &'a mut S,
}

/// A keyword lookup for samples that have none.
pub fn no_keywords(_: &str) -> Option<String> {
    None
}

/// The value of one column for one sample, before it is written.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// The sample has nothing for this column.
    Missing,
    /// A statistic.
    Number(f64),
    /// A keyword's value.
    Text(String),
}

/// How a table is exported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableOptions {
    /// How numbers are written.
    pub numbers: NumberStyle,
    /// Whether the table ends with FlowJo's `Mean` and `SD` rows.
    pub summary_rows: bool,
}

impl Default for TableOptions {
    /// FlowJo's export: its number format, and the Mean and SD rows.
    fn default() -> TableOptions {
        TableOptions {
            numbers: NumberStyle::FlowJo,
            summary_rows: true,
        }
    }
}

/// The values of all a table's columns for one sample, hidden ones
/// included, since a formula column may read a hidden column. Formula
/// columns are [`Value::Missing`] here: [`TableRun`] computes them once it
/// has every row.
///
/// The sample is gated once, and every statistic the table asks about is
/// computed in the gating engine's usual passes over it. A column whose
/// population, ancestor or parameter the sample does not have is
/// [`Value::Missing`], and so is a statistic with no value, such as a mean
/// of no events.
pub fn sample_values<S: EventSource + ?Sized>(
    definition: &TableDefinition,
    sample: &mut SampleInput<'_, S>,
) -> Result<Vec<Value>, TableError> {
    let mut values = Vec::new();
    let mut requests = Vec::new();
    let mut asked = Vec::new();
    for column in &definition.columns {
        match &column.value {
            ColumnValue::Formula(_) => values.push(Value::Missing),
            ColumnValue::Keyword(name) => {
                values.push((sample.keywords)(name).map_or(Value::Missing, Value::Text));
            }
            ColumnValue::Statistic {
                population,
                statistic,
                parameter,
            } => {
                if let Some(request) = request(sample, population, statistic, parameter.as_deref()) {
                    requests.push(request);
                    asked.push(values.len());
                }
                values.push(Value::Missing);
            }
        }
    }
    if !requests.is_empty() {
        let evaluation = sample.tree.evaluate(sample.scales, sample.source)?;
        let statistics = evaluation.statistics(sample.tree, sample.scales, sample.source, &requests)?;
        for (at, statistic) in asked.into_iter().zip(statistics) {
            if let Some(number) = statistic {
                values[at] = Value::Number(number);
            }
        }
    }
    Ok(values)
}

/// The gating engine's request for a column, or `None` when the sample has
/// no such population, ancestor or parameter.
fn request<S: EventSource + ?Sized>(
    sample: &SampleInput<'_, S>,
    path: &str,
    kind: &StatisticKind,
    parameter: Option<&str>,
) -> Option<StatRequest> {
    let path = path.trim_start_matches('/');
    let population = if path.is_empty() {
        None
    } else {
        Some(find_population(sample.tree, None, path)?)
    };
    let parameter = || {
        let name = parameter?;
        sample.parameters.iter().position(|p| p == name)
    };
    let statistic = match kind {
        StatisticKind::Count => Statistic::Count,
        StatisticKind::FreqOfParent => Statistic::FreqOfParent,
        StatisticKind::FreqOfGrandparent => Statistic::FreqOfGrandparent,
        StatisticKind::FreqOfTotal => Statistic::FreqOfTotal,
        StatisticKind::FreqOf(ancestor) => {
            Statistic::FreqOf(find_ancestor(sample.tree, population?, ancestor)?)
        }
        StatisticKind::Mean => Statistic::Mean(parameter()?),
        StatisticKind::GeometricMean => Statistic::GeometricMean(parameter()?),
        StatisticKind::Median => Statistic::Median(parameter()?),
        StatisticKind::Percentile(percent) => Statistic::Percentile(parameter()?, *percent),
        StatisticKind::Mode => Statistic::Mode(parameter()?),
        StatisticKind::Sd => Statistic::Sd(parameter()?),
        StatisticKind::Cv => Statistic::Cv(parameter()?),
        StatisticKind::RobustSd => Statistic::RobustSd(parameter()?),
        StatisticKind::RobustCv => Statistic::RobustCv(parameter()?),
        StatisticKind::MedianAbsDev => Statistic::MedianAbsDev(parameter()?),
        StatisticKind::MedianAbsDevPercent => Statistic::MedianAbsDevPercent(parameter()?),
    };
    Some(StatRequest {
        population,
        statistic,
    })
}

/// The population at `path` under `parent`. A name may itself hold a `/`,
/// so every child whose name starts the path is tried.
fn find_population(tree: &GatingTree, parent: Option<PopulationId>, path: &str) -> Option<PopulationId> {
    tree.children(parent).find_map(|child| {
        let rest = path.strip_prefix(child.name.as_str())?;
        if rest.is_empty() {
            return Some(child.id);
        }
        find_population(tree, Some(child.id), rest.strip_prefix('/')?)
    })
}

/// The nearest population above `population` with this name.
fn find_ancestor(tree: &GatingTree, population: PopulationId, name: &str) -> Option<PopulationId> {
    let mut above = tree.get(population)?.parent;
    while let Some(id) = above {
        let ancestor = tree.get(id)?;
        if ancestor.name == name {
            return Some(id);
        }
        above = ancestor.parent;
    }
    None
}

/// What a column's Mean and SD rows need, kept as the rows go by: three
/// numbers, however many samples the table has.
#[derive(Debug, Clone, Copy, Default)]
struct Summary {
    count: u64,
    /// The plain running sum, which gives the mean FlowJo shows.
    sum: f64,
    /// A running mean and sum of squared distances from it, for the SD.
    mean: f64,
    squares: f64,
}

impl Summary {
    fn add(&mut self, value: f64) {
        self.count += 1;
        self.sum += value;
        let before = value - self.mean;
        self.mean += before / self.count as f64;
        self.squares += before * (value - self.mean);
    }

    fn mean(&self) -> Option<f64> {
        (self.count > 0).then(|| self.sum / self.count as f64)
    }

    /// The standard deviation with `n - 1` in the denominator.
    fn sd(&self) -> Option<f64> {
        (self.count > 1).then(|| (self.squares / (self.count - 1) as f64).sqrt())
    }
}

/// How a column's Mean and SD are written. A mean of counts is not a count,
/// so it is rounded like any number.
fn summary_kind(column: &ColumnDefinition) -> ValueKind {
    match column.value_kind() {
        ValueKind::Count => ValueKind::Plain,
        kind => kind,
    }
}

/// A number of a column as the table writes it: the cell, and the number
/// the column's Mean and SD rows count, which is the rounded one in
/// FlowJo's number style.
pub fn written(value: f64, column: &ColumnDefinition, style: NumberStyle) -> (Cell, Option<f64>) {
    let shown = show_number(value, column.value_kind(), style);
    (shown.cell, shown.number)
}

/// What is behind a column's Mean and SD rows.
#[derive(Debug, Clone, PartialEq)]
pub struct SummaryWork {
    /// How many numbers the column has.
    pub count: u64,
    /// Their sum.
    pub sum: f64,
    /// The sum of their squared distances from the mean.
    pub squares: f64,
    /// The mean, and its cell.
    pub mean: Option<(f64, Cell)>,
    /// The standard deviation, and its cell.
    pub sd: Option<(f64, Cell)>,
}

/// The working of a column's Mean and SD rows, from the numbers its cells
/// show ([`written`]).
pub fn explain_summary(numbers: &[f64], column: &ColumnDefinition, style: NumberStyle) -> SummaryWork {
    let mut summary = Summary::default();
    numbers.iter().for_each(|number| summary.add(*number));
    let cell = |value: f64| (value, show_number(value, summary_kind(column), style).cell);
    SummaryWork {
        count: summary.count,
        sum: summary.sum,
        squares: summary.squares,
        mean: summary.mean().map(cell),
        sd: summary.sd().map(cell),
    }
}

/// A summary row: its label, and what it shows of a column.
type SummaryRow = (&'static str, fn(&Summary) -> Option<f64>);

/// A table being exported: rows go in one at a time and straight out to the
/// sink, so memory does not grow with the number of samples.
///
/// ```
/// use flowgo_table::{ColumnDefinition, CsvSink, StatisticKind, TableDefinition, TableOptions, TableRun, Value};
///
/// # fn main() -> Result<(), flowgo_table::TableError> {
/// let table = TableDefinition::new("Live cells")
///     .with(ColumnDefinition::statistic("Cells/Live", StatisticKind::FreqOfParent));
///
/// let mut run = TableRun::start(&table, TableOptions::default(), CsvSink::new(Vec::new()))?;
/// run.add_row("A01", &[Value::Number(81.25)])?;
/// run.add_row("A02", &[Value::Number(64.0)])?;
/// let csv = run.finish()?.into_inner();
///
/// let expected = ",Cells/Live | Freq. of Parent\r\nA01,81.2 %\r\nA02,64.0 %\r\nMean,72.6 %\r\nSD,12.2 %\r\n";
/// assert_eq!(String::from_utf8_lossy(&csv), expected);
/// # Ok(())
/// # }
/// ```
pub struct TableRun<'d, K: TableSink> {
    definition: &'d TableDefinition,
    columns: Vec<&'d ColumnDefinition>,
    options: TableOptions,
    sink: K,
    summaries: Vec<Summary>,
    rows: u64,
    /// The row being built, reused from row to row.
    cells: Vec<Cell>,
    /// For a table with formula columns: every row, by sample name, with a
    /// value per column of the definition, kept until the formulas can be
    /// computed at [`TableRun::finish`]. A formula may read the first row,
    /// the row before or the row after, so such a table is written at the
    /// end rather than row by row.
    held: Option<Vec<(String, Vec<Value>)>>,
}

impl<'d, K: TableSink> TableRun<'d, K> {
    /// Starts the export and writes the header row: an empty first cell,
    /// then one header per visible column.
    pub fn start(
        definition: &'d TableDefinition,
        options: TableOptions,
        mut sink: K,
    ) -> Result<TableRun<'d, K>, TableError> {
        let columns: Vec<&ColumnDefinition> = definition.visible().collect();
        let mut cells = vec![Cell::Empty];
        cells.extend(columns.iter().map(|column| Cell::Text(column.label())));
        sink.write_row(&cells)?;
        Ok(TableRun {
            definition,
            summaries: vec![Summary::default(); columns.len()],
            columns,
            options,
            sink,
            rows: 0,
            cells,
            held: definition
                .columns
                .iter()
                .any(|column| matches!(column.value, ColumnValue::Formula(_)))
                .then(Vec::new),
        })
    }

    /// Gates the sample, computes its row and writes it.
    pub fn add_sample<S: EventSource + ?Sized>(
        &mut self,
        mut sample: SampleInput<'_, S>,
    ) -> Result<(), TableError> {
        let values = sample_values(self.definition, &mut sample)?;
        self.add_full_row(sample.name, values)
    }

    /// Writes a row from values the caller already has, one per visible
    /// column. Hidden columns are empty to the table's formulas; to give
    /// them values, use [`TableRun::add_full_row`]. Values given for
    /// formula columns are replaced by the formulas' results.
    pub fn add_row(&mut self, name: &str, values: &[Value]) -> Result<(), TableError> {
        if values.len() != self.columns.len() {
            return Err(TableError::WrongColumnCount {
                expected: self.columns.len(),
                found: values.len(),
            });
        }
        if self.held.is_some() {
            let mut given = values.iter();
            let full = self
                .definition
                .columns
                .iter()
                .map(|column| {
                    if column.hidden {
                        Value::Missing
                    } else {
                        given.next().cloned().unwrap_or(Value::Missing)
                    }
                })
                .collect();
            return self.add_full_row(name, full);
        }
        self.write_values(name, values)
    }

    /// Writes a row from values the caller already has, one per column of
    /// the definition, hidden ones included.
    pub fn add_full_row(&mut self, name: &str, values: Vec<Value>) -> Result<(), TableError> {
        if values.len() != self.definition.columns.len() {
            return Err(TableError::WrongColumnCount {
                expected: self.definition.columns.len(),
                found: values.len(),
            });
        }
        if let Some(held) = &mut self.held {
            held.push((name.to_owned(), values));
            self.rows += 1;
            return Ok(());
        }
        let shown: Vec<Value> = self
            .definition
            .columns
            .iter()
            .zip(values)
            .filter(|(column, _)| !column.hidden)
            .map(|(_, value)| value)
            .collect();
        self.write_values(name, &shown)
    }

    /// Writes one row of visible values.
    fn write_values(&mut self, name: &str, values: &[Value]) -> Result<(), TableError> {
        self.cells.clear();
        self.cells.push(Cell::Text(name.to_owned()));
        for ((value, column), summary) in values.iter().zip(&self.columns).zip(&mut self.summaries) {
            let cell = match value {
                Value::Missing => Cell::Empty,
                Value::Text(text) => Cell::Text(text.clone()),
                Value::Number(number) => {
                    let shown = show_number(*number, column.value_kind(), self.options.numbers);
                    if let Some(number) = shown.number {
                        summary.add(number);
                    }
                    shown.cell
                }
            };
            self.cells.push(cell);
        }
        self.rows += 1;
        self.sink.write_row(&self.cells)
    }

    /// Sample rows written so far.
    pub fn rows(&self) -> u64 {
        self.rows
    }

    /// Writes the Mean and SD rows, if the options ask for them, completes
    /// the export and gives the sink back.
    ///
    /// The two rows are computed from the cells as written. In FlowJo's
    /// number style that is from the rounded values, which is what FlowJo
    /// itself does: its SD of a column is the SD of the numbers on the page.
    /// A column with no numbers has empty cells in both rows, and the SD of
    /// a single sample is empty.
    ///
    /// A table with formula columns computes them here and writes its rows.
    /// A formula that cannot be computed leaves its cells empty; the reason
    /// is given by [`crate::formula::check`].
    pub fn finish(mut self) -> Result<K, TableError> {
        if let Some(held) = self.held.take() {
            let (names, mut rows): (Vec<String>, Vec<Vec<Value>>) = held.into_iter().unzip();
            crate::formula::fill(self.definition, &mut rows);
            for (name, values) in names.iter().zip(rows) {
                let shown: Vec<Value> = self
                    .definition
                    .columns
                    .iter()
                    .zip(values)
                    .filter(|(column, _)| !column.hidden)
                    .map(|(_, value)| value)
                    .collect();
                self.write_values(name, &shown)?;
                self.rows -= 1;
            }
        }
        if self.options.summary_rows {
            let rows: [SummaryRow; 2] = [("Mean", Summary::mean), ("SD", Summary::sd)];
            for (label, statistic) in rows {
                self.cells.clear();
                self.cells.push(Cell::Text(label.to_owned()));
                for (column, summary) in self.columns.iter().zip(&self.summaries) {
                    let cell = statistic(summary).map_or(Cell::Empty, |number| {
                        show_number(number, summary_kind(column), self.options.numbers).cell
                    });
                    self.cells.push(cell);
                }
                self.sink.write_row(&self.cells)?;
            }
        }
        self.sink.finish()?;
        Ok(self.sink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::MemoryTable;

    fn texts(table: &MemoryTable) -> Vec<Vec<&str>> {
        table
            .rows
            .iter()
            .map(|row| row.iter().map(Cell::text).collect())
            .collect()
    }

    fn frequencies() -> TableDefinition {
        TableDefinition::new("T").with(ColumnDefinition::statistic("Cells", StatisticKind::FreqOfParent))
    }

    #[test]
    fn mean_and_sd_come_from_the_rounded_values() {
        // In full these are 2.004 and 2.996: mean 2.50, SD 0.70. As written
        // they are 2.00 and 3.00: mean 2.50, SD 0.71, which is FlowJo's answer.
        let table = frequencies();
        let mut run = TableRun::start(&table, TableOptions::default(), MemoryTable::default()).unwrap();
        run.add_row("a", &[Value::Number(2.004)]).unwrap();
        run.add_row("b", &[Value::Number(2.996)]).unwrap();
        assert_eq!(run.rows(), 2);
        let out = run.finish().unwrap();
        assert_eq!(
            texts(&out),
            [
                vec!["", "Cells | Freq. of Parent"],
                vec!["a", "2.00 %"],
                vec!["b", "3.00 %"],
                vec!["Mean", "2.50 %"],
                vec!["SD", "0.71 %"]
            ]
        );

        let options = TableOptions {
            numbers: NumberStyle::Full,
            ..TableOptions::default()
        };
        let mut run = TableRun::start(&table, options, MemoryTable::default()).unwrap();
        run.add_row("a", &[Value::Number(2.004)]).unwrap();
        run.add_row("b", &[Value::Number(2.996)]).unwrap();
        let out = run.finish().unwrap();
        assert_eq!(out.rows[1][1].text(), "2.004");
        assert_eq!(out.rows[3][1].text(), "2.5");
        assert!(matches!(out.rows[4][1], Cell::Number { value, .. } if (value - 0.701_449).abs() < 1e-6));
    }

    #[test]
    fn the_summary_rows_can_be_worked_out_again() {
        let column = ColumnDefinition::statistic("Cells", StatisticKind::FreqOfParent);
        let table = TableDefinition::new("T").with(column.clone());
        let values = [81.25, 64.04, 7.777, 99.96];
        let options = TableOptions::default();
        let mut run = TableRun::start(&table, options, MemoryTable::default()).unwrap();
        let mut numbers = Vec::new();
        for value in values {
            run.add_row("A", &[Value::Number(value)]).unwrap();
            numbers.extend(written(value, &column, options.numbers).1);
        }
        assert_eq!(numbers, [81.2, 64.0, 7.78, 100.0]);
        let rows = run.finish().unwrap().rows;
        let work = explain_summary(&numbers, &column, options.numbers);
        assert_eq!((work.count, work.mean.unwrap().1), (4, rows[5][1].clone()));
        assert_eq!(work.sd.unwrap().1, rows[6][1]);
        assert_eq!(work.sum, 81.2 + 64.0 + 7.78 + 100.0);
    }

    #[test]
    fn a_mean_on_a_decimal_tie_rounds_to_even() {
        // 78.4 and 78.5 average to exactly 78.45, which FlowJo writes as 78.4.
        let table = frequencies();
        let mut run = TableRun::start(&table, TableOptions::default(), MemoryTable::default()).unwrap();
        run.add_row("a", &[Value::Number(78.4)]).unwrap();
        run.add_row("b", &[Value::Number(78.5)]).unwrap();
        let out = run.finish().unwrap();
        assert_eq!(out.rows[3][1].text(), "78.4 %");
    }

    #[test]
    fn missing_values_and_text_stay_out_of_the_summary() {
        let table = TableDefinition::new("T")
            .with(ColumnDefinition::statistic("Cells", StatisticKind::Count))
            .with(ColumnDefinition::keyword("$WELLID"))
            .with(ColumnDefinition::statistic_of("Cells", StatisticKind::Mean, "X"));
        let options = TableOptions::default();
        let mut run = TableRun::start(&table, options, MemoryTable::default()).unwrap();
        run.add_row(
            "a",
            &[Value::Number(1000.0), Value::Text("A1".into()), Value::Missing],
        )
        .unwrap();
        run.add_row(
            "b",
            &[Value::Number(2001.0), Value::Missing, Value::Number(f64::NAN)],
        )
        .unwrap();
        run.add_row(
            "c",
            &[Value::Missing, Value::Text("A3".into()), Value::Number(5.0)],
        )
        .unwrap();
        assert!(matches!(
            run.add_row("d", &[Value::Missing]),
            Err(TableError::WrongColumnCount {
                expected: 3,
                found: 1
            })
        ));
        let out = run.finish().unwrap();
        assert_eq!(
            texts(&out)[1..],
            [
                vec!["a", "1000", "A1", ""],
                vec!["b", "2001", "", ""],
                vec!["c", "", "A3", "5.00"],
                vec!["Mean", "1500", "", "5.00"],
                vec!["SD", "708", "", ""]
            ]
        );
    }

    #[test]
    fn summary_rows_can_be_left_out() {
        let table = frequencies();
        let options = TableOptions {
            summary_rows: false,
            ..TableOptions::default()
        };
        let mut run = TableRun::start(&table, options, MemoryTable::default()).unwrap();
        run.add_row("a", &[Value::Number(50.0)]).unwrap();
        assert_eq!(run.finish().unwrap().rows.len(), 2);
    }
}
