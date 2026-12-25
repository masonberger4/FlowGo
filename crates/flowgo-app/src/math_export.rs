//! The math behind a table, on a second sheet of its Excel export.
//!
//! The sheet `Math` has one row for each formula, input, step and result
//! of every calculated number in the table, so that a number can be
//! followed, or redone, without FlowGo. Each number's math is the one its
//! cell opens to in the table editor (`math.table`), from the same
//! functions. It is written a sample at a time.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use flowgo_table::{
    Cell, TableDefinition, TableError, TableOptions, TableRun, TableSink, Value, XlsxFile, formula,
};

use crate::error::AppError;
use crate::math::{Math, TableMathArgs, formula_math, num, round_for_table, summary_math};
use crate::off_scale_results::Beside;
use crate::session::Session;
use crate::tables::{
    ColumnRecord, ColumnSpec, Problems, RunTable, TableRecord, formula_problems, table_error,
};

/// The sheet's columns and their widths, in characters.
const COLUMNS: [(&str, f64); 6] = [
    ("Sample", 28.0),
    ("Column", 34.0),
    ("Part", 9.0),
    ("What", 44.0),
    ("Calculation", 64.0),
    ("Value", 22.0),
];
/// Characters an Excel cell holds, with room to spare.
const CELL_TEXT: usize = 32_000;

/// The file, while the table's own rows and the math are both written.
struct Shared(Rc<RefCell<XlsxFile>>);

impl TableSink for Shared {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        self.0.borrow_mut().write_row(cells)
    }

    /// Nothing yet: the math goes on after the table's last row.
    fn finish(&mut self) -> Result<(), TableError> {
        Ok(())
    }
}

/// The sheet `Math` while it is written.
pub(crate) struct MathSheet<'a> {
    file: Rc<RefCell<XlsxFile>>,
    table: &'a TableRecord,
    run: &'a RunTable,
    /// Whether hidden columns are explained too: a formula may read them.
    hidden: bool,
    /// The notes written so far, per column. One that every number of a
    /// column has is written once.
    said: HashSet<(usize, String)>,
}

fn text(text: &str) -> Cell {
    match text.char_indices().nth(CELL_TEXT) {
        Some((end, _)) => Cell::Text(format!("{}…", &text[..end])),
        None => Cell::Text(text.to_owned()),
    }
}

/// A value as a number Excel can calculate with, when it is one. Text that
/// only looks like a number, such as a keyword's 007, stays text.
fn value(written: &str) -> Cell {
    let digits = written.trim_start_matches('-');
    let plain = digits.starts_with(|c: char| c.is_ascii_digit())
        && !(digits.starts_with('0') && digits[1..].starts_with(|c: char| c.is_ascii_digit()));
    match written.parse::<f64>() {
        Ok(number) if plain && number.is_finite() => Cell::Number {
            value: number,
            text: num(number),
        },
        _ => text(written),
    }
}

impl<'a> MathSheet<'a> {
    /// Adds the sheet to a file. `first` heads the column that names the
    /// table's rows.
    pub(crate) fn start(
        mut file: XlsxFile,
        first: &'static str,
        table: &'a TableRecord,
        run: &'a RunTable,
    ) -> Result<MathSheet<'a>, AppError> {
        let mut columns = COLUMNS;
        columns[0].0 = first;
        file.add_sheet("Math", &columns).map_err(table_error)?;
        Ok(MathSheet {
            file: Rc::new(RefCell::new(file)),
            table,
            run,
            hidden: false,
            said: HashSet::new(),
        })
    }

    /// The file, to go on with or to finish.
    pub(crate) fn into_file(self) -> Result<XlsxFile, AppError> {
        Rc::try_unwrap(self.file)
            .map(RefCell::into_inner)
            .map_err(|_| AppError::invalid("The file of the math is still being written."))
    }

    fn label(&self, column: usize) -> String {
        let record = &self.table.columns[column];
        let label = record.definition().label();
        if record.hidden {
            format!("{label} (hidden)")
        } else {
            label
        }
    }

    /// The calculated columns this sheet explains, statistics or formulas.
    fn columns(&self, formulas: bool) -> Vec<usize> {
        let wanted = |column: &ColumnRecord| match column.value {
            ColumnSpec::Keyword { .. } => false,
            ColumnSpec::Statistic { .. } => !formulas,
            ColumnSpec::Formula { .. } => formulas,
        };
        let columns = self.table.columns.iter().enumerate();
        columns
            .filter(|(_, column)| wanted(column) && (self.hidden || !column.hidden))
            .map(|(at, _)| at)
            .collect()
    }

    fn arguments(&self, column: usize) -> TableMathArgs {
        TableMathArgs {
            id: self.run.id,
            group: self.run.group,
            column,
            sample: None,
            summary: None,
        }
    }

    fn line(
        &self,
        sample: &str,
        column: &str,
        part: &str,
        [what, math]: [&str; 2],
        result: Cell,
    ) -> Result<(), AppError> {
        let cells = [
            text(sample),
            text(column),
            text(part),
            text(what),
            text(math),
            result,
        ];
        self.file
            .borrow_mut()
            .write_sheet_row(&cells)
            .map_err(table_error)
    }

    /// Why a cell has no math.
    fn problem(&self, sample: &str, column: &str, why: &str) -> Result<(), AppError> {
        self.line(sample, column, "Note", [why, ""], Cell::Empty)
    }

    /// The rows of one number.
    pub(crate) fn number(
        &mut self,
        sample: &str,
        column: usize,
        title: &str,
        math: &Math,
    ) -> Result<(), AppError> {
        let label = self.label(column);
        self.line(sample, &label, "Formula", [title, &math.formula], Cell::Empty)?;
        for input in &math.inputs {
            let given = input.value.as_deref().map_or(Cell::Empty, value);
            self.line(sample, &label, "Input", [&input.name, ""], given)?;
        }
        for step in &math.steps {
            let result = step.result.as_deref().map_or(Cell::Empty, value);
            self.line(sample, &label, "Step", [&step.what, &step.math], result)?;
        }
        // The last step gives the number as the table shows it.
        let shown = math.steps.last().and_then(|step| step.result.as_ref());
        let shown = math.result.as_ref().map(|full| shown.unwrap_or(full));
        let result = shown.map_or(Cell::Empty, |shown| value(shown));
        self.line(sample, &label, "Result", ["", ""], result)?;
        for note in &math.notes {
            let first = self.said.insert((column, note.clone()));
            if first || math.result.is_none() {
                self.problem(sample, &label, note)?;
            }
        }
        Ok(())
    }

    /// The statistics of one sample's row.
    fn statistics(&mut self, session: &Session, id: u64, name: &str) -> Result<(), AppError> {
        let columns = self.columns(false);
        if columns.is_empty() {
            return Ok(());
        }
        let sample = match session.sampled(id) {
            Ok(sample) => sample,
            Err(error) => return self.problem(name, "", &error.message),
        };
        for column in columns {
            let record = &self.table.columns[column];
            let math = record.request(&sample).and_then(|request| {
                let request = request.ok_or("That column holds no statistic.")?;
                session
                    .math_of(&sample, &request, None, false)
                    .map_err(|error| error.message)
            });
            match math {
                Ok(mut math) => {
                    round_for_table(&mut math, record);
                    let population = math.place.strip_suffix(&format!(" · {}", sample.record.name));
                    let title = format!("{}, {}", math.title, population.unwrap_or(&math.place));
                    self.number(name, column, &title, &math)?;
                }
                Err(why) => self.problem(name, &self.label(column), &why)?,
            }
        }
        Ok(())
    }

    /// The formulas of the row `at`, over rows whose formulas are filled.
    fn formulas(
        &mut self,
        definition: &TableDefinition,
        (samples, names, rows): (&[u64], &[String], &[Vec<Value>]),
        at: usize,
    ) -> Result<(), AppError> {
        for column in self.columns(true) {
            let ColumnSpec::Formula { formula: written } = &self.table.columns[column].value else {
                continue;
            };
            match formula::explain_filled(definition, rows, at, column) {
                Ok(work) => {
                    let arguments = self.arguments(column);
                    let math = formula_math(self.table, &work, written, (samples, names, at), &arguments);
                    self.number(&names[at], column, "", &math)?;
                }
                Err(why) => {
                    let why = format!("The formula cannot be computed: {why}.");
                    self.problem(&names[at], &self.label(column), &why)?;
                }
            }
        }
        Ok(())
    }

    /// The Mean and SD rows.
    fn summaries(&mut self, samples: &[u64], names: &[String], rows: &[Vec<Value>]) -> Result<(), AppError> {
        let mut columns = [self.columns(false), self.columns(true)].concat();
        columns.retain(|column| !self.table.columns[*column].hidden);
        columns.sort_unstable();
        for (name, is_mean) in [("Mean", true), ("SD", false)] {
            for &column in &columns {
                let values = rows.iter().map(|row| row[column].clone());
                let numbers = names.iter().cloned().zip(values).zip(samples.iter().copied());
                let mut math = summary_math(self.table, numbers, is_mean, &self.arguments(column));
                // They are the column itself, right there on the first sheet.
                math.inputs.clear();
                let title = math.title.clone();
                self.number(name, column, &title, &math)?;
            }
        }
        Ok(())
    }
}

impl Session {
    /// Writes a table to an Excel file as [`Session::export_table`] does,
    /// with the math of its numbers on a second sheet. Gives the sample
    /// rows written.
    pub(crate) fn export_with_math(
        &self,
        path: &Path,
        table: &TableRecord,
        samples: &[u64],
        options: TableOptions,
        arguments: &RunTable,
        problems: &mut Problems,
    ) -> Result<u64, AppError> {
        let definition = table.definition();
        let columns: Vec<&ColumnRecord> = table.columns.iter().collect();
        let file = XlsxFile::create(path).map_err(table_error)?;
        let mut sheet = MathSheet::start(file, "Sample", table, arguments)?;
        // Hidden columns are explained too when a formula may read them.
        sheet.hidden = formula_problems(&definition, problems);
        let file = Rc::clone(&sheet.file);
        let has_summary = options.summary_rows;
        let computed = self.computed(samples, &columns, sheet.hidden, problems);
        let sink = Beside::new(Shared(Rc::clone(&file)), computed.beside(&columns));
        let mut run = TableRun::start(&definition, options, sink).map_err(table_error)?;
        // A formula that reads another row waits for all of them.
        let wait = formula::reads_other_rows(&definition);
        let mut names = Vec::with_capacity(samples.len());
        let mut rows = Vec::with_capacity(samples.len());
        for (&id, (name, values)) in samples.iter().zip(computed.rows) {
            run.add_full_row(&name, values.clone()).map_err(table_error)?;
            sheet.statistics(self, id, &name)?;
            names.push(name);
            rows.push(values);
            if !wait {
                let last = rows.len() - 1;
                formula::fill(&definition, &mut rows[last..]);
                sheet.formulas(&definition, (&[id], &names[last..], &rows[last..]), 0)?;
            }
        }
        if wait {
            formula::fill(&definition, &mut rows);
            for at in 0..rows.len() {
                sheet.formulas(&definition, (samples, &names, &rows), at)?;
            }
        }
        let written = run.rows();
        run.finish().map_err(table_error)?;
        if has_summary {
            sheet.summaries(samples, &names, &rows)?;
        }
        file.borrow_mut().finish().map_err(table_error)?;
        Ok(written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numbers_become_numbers() {
        for (written, number) in [("83.0", 83.0), ("-0.5", -0.5), ("0", 0.0), ("1.5e-7", 1.5e-7)] {
            assert!(
                matches!(value(written), Cell::Number { value, .. } if value == number),
                "{written}"
            );
        }
        for written in ["007", "83.0 %", "inf", "NaN", "", "-", "1,000", "A1"] {
            assert_eq!(value(written), Cell::Text(written.into()));
        }
        assert_eq!(text(&"é".repeat(40_000)).text().chars().count(), CELL_TEXT + 1);
    }
}
