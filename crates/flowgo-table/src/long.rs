//! The long ("tidy") layout, for Tableau and other tools that want one
//! header row and one value per row.
//!
//! [`LongSink`] sits between a [`crate::TableRun`] and a file sink. The run
//! writes its usual wide rows, one per sample; the long sink turns each one
//! into one row per statistic or formula column. Keyword columns are the
//! sample's attributes and repeat on each of its rows. The header row is
//! always the same shape:
//!
//! `Sample`, one column per keyword column, `Population`, `Population Path`,
//! `Statistic`, `Parameter`, `Measure`, `Value`, `Text Value`.
//!
//! `Value` holds numbers only, so a tool that reads the sheet sees one
//! numeric field; a formula whose result is text puts it in `Text Value`.
//! Use it with [`crate::NumberStyle::Full`] and no summary rows: Mean and
//! SD rows are not samples, and Tableau computes its own.

use crate::definition::{ColumnDefinition, ColumnValue, TableDefinition};
use crate::error::TableError;
use crate::format::Cell;
use crate::sink::TableSink;

/// The fields of the long layout, after the sample and its keywords.
pub const LONG_FIELDS: [&str; 7] = [
    "Population",
    "Population Path",
    "Statistic",
    "Parameter",
    "Measure",
    "Value",
    "Text Value",
];

/// What a visible column becomes in the long layout.
enum Part {
    /// A keyword: a column of its own, repeated on each of the sample's rows.
    Attribute,
    /// A statistic or formula: a row of its own per sample.
    Measure([Cell; 5]),
}

/// Turns a table's wide rows into long rows and writes them to `K`.
pub struct LongSink<K: TableSink> {
    inner: K,
    parts: Vec<Part>,
    header: Vec<Cell>,
    header_written: bool,
    row: Vec<Cell>,
    rows: u64,
}

impl<K: TableSink> LongSink<K> {
    /// A long sink for `definition`'s visible columns, writing to `inner`.
    pub fn new(definition: &TableDefinition, inner: K) -> LongSink<K> {
        let mut parts = Vec::new();
        let mut header = vec![Cell::Text("Sample".into())];
        for column in definition.visible() {
            match &column.value {
                ColumnValue::Keyword(_) => {
                    header.push(Cell::Text(column.label()));
                    parts.push(Part::Attribute);
                }
                _ => parts.extend(measure_cells(column).map(Part::Measure)),
            }
        }
        for name in LONG_FIELDS {
            header.push(text(name));
        }
        unique_headers(&mut header);
        LongSink {
            inner,
            parts,
            header,
            header_written: false,
            row: Vec::new(),
            rows: 0,
        }
    }

    /// Long rows written so far, besides the header.
    pub fn rows(&self) -> u64 {
        self.rows
    }

    /// The sink underneath, after [`TableSink::finish`].
    pub fn into_inner(self) -> K {
        self.inner
    }
}

/// What a statistic or formula column is about, as the long layout has it:
/// population, its path, statistic, parameter and the column's header.
/// Nothing for a keyword column.
pub fn measure_cells(column: &ColumnDefinition) -> Option<[Cell; 5]> {
    let label = Cell::Text(column.label());
    match &column.value {
        ColumnValue::Keyword(_) => None,
        ColumnValue::Statistic {
            population,
            statistic,
            parameter,
        } => {
            let path = population.trim_matches('/');
            let name = path.rsplit('/').next().filter(|name| !name.is_empty());
            Some([
                text(name.unwrap_or("All events")),
                text(path),
                Cell::Text(statistic.flowjo_name()),
                parameter.as_deref().map_or(Cell::Empty, text),
                label,
            ])
        }
        ColumnValue::Formula(_) => Some([Cell::Empty, Cell::Empty, text("Formula"), Cell::Empty, label]),
    }
}

fn text(value: &str) -> Cell {
    Cell::Text(value.to_owned())
}

/// Tableau needs each field's name once: a repeated header gets " (2)",
/// " (3)" and so on.
pub fn unique_headers(header: &mut [Cell]) {
    let mut seen: Vec<String> = Vec::new();
    for cell in header.iter_mut() {
        let base = cell.text().to_owned();
        let mut name = base.clone();
        let mut n = 1;
        while seen.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
            n += 1;
            name = format!("{base} ({n})");
        }
        seen.push(name.clone());
        *cell = Cell::Text(name);
    }
}

impl<K: TableSink> TableSink for LongSink<K> {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        if !self.header_written {
            // The run's own header row comes first; the long one replaces it.
            self.header_written = true;
            return self.inner.write_row(&self.header);
        }
        let sample = cells.first().cloned().unwrap_or(Cell::Empty);
        let values = cells.get(1..).unwrap_or_default();
        let attributes: Vec<Cell> = self
            .parts
            .iter()
            .zip(values.iter().chain(std::iter::repeat(&Cell::Empty)))
            .filter(|(part, _)| matches!(part, Part::Attribute))
            .map(|(_, cell)| cell.clone())
            .collect();
        for (part, cell) in self
            .parts
            .iter()
            .zip(values.iter().chain(std::iter::repeat(&Cell::Empty)))
        {
            let Part::Measure(about) = part else {
                continue;
            };
            self.row.clear();
            self.row.push(sample.clone());
            self.row.extend(attributes.iter().cloned());
            self.row.extend(about.iter().cloned());
            match cell {
                Cell::Number { .. } => {
                    self.row.push(cell.clone());
                    self.row.push(Cell::Empty);
                }
                Cell::Text(_) => {
                    self.row.push(Cell::Empty);
                    self.row.push(cell.clone());
                }
                Cell::Empty => {
                    self.row.push(Cell::Empty);
                    self.row.push(Cell::Empty);
                }
            }
            self.rows += 1;
            self.inner.write_row(&self.row)?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), TableError> {
        if !self.header_written {
            self.header_written = true;
            self.inner.write_row(&self.header)?;
        }
        self.inner.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definition::StatisticKind;
    use crate::engine::{TableOptions, TableRun, Value};
    use crate::format::NumberStyle;
    use crate::sink::MemoryTable;

    fn texts(row: &[Cell]) -> Vec<String> {
        row.iter().map(|c| c.text().to_owned()).collect()
    }

    #[test]
    fn a_wide_row_becomes_one_row_per_statistic() {
        let definition = TableDefinition {
            name: "T".into(),
            columns: vec![
                ColumnDefinition {
                    value: ColumnValue::Keyword("$WELLID".into()),
                    rename: Some("Well".into()),
                    hidden: false,
                },
                ColumnDefinition::statistic("Cells/Live", StatisticKind::FreqOfParent),
                ColumnDefinition {
                    value: ColumnValue::Statistic {
                        population: "Cells/Live".into(),
                        statistic: StatisticKind::GeometricMean,
                        parameter: Some("FL1-A".into()),
                    },
                    rename: None,
                    hidden: false,
                },
                ColumnDefinition {
                    value: ColumnValue::Keyword("hidden".into()),
                    rename: None,
                    hidden: true,
                },
                ColumnDefinition {
                    value: ColumnValue::Keyword("WELL".into()),
                    rename: None,
                    hidden: false,
                },
            ],
        };
        let options = TableOptions {
            numbers: NumberStyle::Full,
            summary_rows: false,
        };
        let sink = LongSink::new(&definition, MemoryTable::default());
        let mut run = TableRun::start(&definition, options, sink).unwrap();
        run.add_full_row(
            "A01.fcs",
            vec![
                Value::Text("A01".into()),
                Value::Number(83.25),
                Value::Missing,
                Value::Text("x".into()),
                Value::Text("A1".into()),
            ],
        )
        .unwrap();
        let sink = run.finish().unwrap();
        assert_eq!(sink.rows(), 2);
        let rows = sink.into_inner().rows;
        assert_eq!(
            texts(&rows[0]),
            [
                "Sample",
                "Well",
                "WELL (2)",
                "Population",
                "Population Path",
                "Statistic",
                "Parameter",
                "Measure",
                "Value",
                "Text Value"
            ]
        );
        assert_eq!(
            texts(&rows[1]),
            [
                "A01.fcs",
                "A01",
                "A1",
                "Live",
                "Cells/Live",
                "Freq. of Parent",
                "",
                "Cells/Live | Freq. of Parent",
                "83.25",
                ""
            ]
        );
        assert!(matches!(rows[1][8], Cell::Number { value, .. } if value == 83.25));
        assert_eq!(texts(&rows[2])[6], "FL1-A");
        assert_eq!(texts(&rows[2])[8], "");
        assert_eq!(rows.len(), 3);
    }
}
