# Table export for Tableau (PR 71)

- `flowgo_table::LongSink` (crates/flowgo-table/src/long.rs) wraps any TableSink and reshapes TableRun's wide rows into long rows; formulas still compute and rows still stream.
- tables.export takes layout "flowjo" (default) or "tableau". Table editor button "Export for Tableau…". The assistant's export_table tool takes layout too.
- Choices: one sheet, one header row: Sample, Well, Plate Row, Plate Column, the table's keyword columns, Population, Population Path, Statistic, Parameter, Measure (FlowJo header), Value (numeric only, full precision), Text Value (text formula results). No Mean or SD rows. Repeated headers get " (2)". .xlsx or .csv.
- Not verified: the file has not been opened in Tableau.
