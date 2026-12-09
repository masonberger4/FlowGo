//! Exports a made-up table of any size, to see how long an export takes and
//! that its memory does not grow with the number of samples.
//!
//! ```text
//! cargo run --release -p flowgo-table --example stream -- 100000 20 /tmp/out.xlsx
//! cargo run --release -p flowgo-table --example stream -- 100000 20 /tmp/out.csv
//! ```

use std::time::Instant;

use flowgo_table::{
    ColumnDefinition, CsvFile, StatisticKind, TableDefinition, TableError, TableOptions, TableRun, TableSink,
    Value, XlsxFile,
};

fn export<K: TableSink>(table: &TableDefinition, rows: usize, sink: K) -> Result<(), TableError> {
    let columns = table.columns.len();
    let mut run = TableRun::start(table, TableOptions::default(), sink)?;
    let mut values = vec![Value::Missing; columns];
    for row in 0..rows {
        for (column, value) in values.iter_mut().enumerate() {
            *value = Value::Number(((row * 37 + column * 101) % 100_000) as f64 / 1000.0);
        }
        run.add_row(
            &format!("Plate {:03} well {:03}", row / 96 + 1, row % 96 + 1),
            &values,
        )?;
    }
    run.finish()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [rows, columns, path] = arguments.as_slice() else {
        return Err("usage: stream ROWS COLUMNS OUT.xlsx|OUT.csv".into());
    };
    let (rows, columns): (usize, usize) = (rows.parse()?, columns.parse()?);
    let mut table = TableDefinition::new("Made-up");
    for column in 0..columns {
        let population = format!("Cells/Single Cells/Population {column}");
        table = table.with(ColumnDefinition::statistic(
            population,
            StatisticKind::FreqOfParent,
        ));
    }
    let started = Instant::now();
    if path.ends_with(".csv") {
        export(&table, rows, CsvFile::create(path)?)?;
    } else {
        export(&table, rows, XlsxFile::create(path)?)?;
    }
    let bytes = std::fs::metadata(path)?.len();
    println!(
        "{rows} rows of {columns} columns in {:.2} s, {bytes} bytes",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
