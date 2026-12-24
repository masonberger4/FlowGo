# Table export (crates/flowgo-table; PR 9)

- TableDefinition, ColumnDefinition, ColumnValue, StatisticKind (from_flowjo, flowjo_name), TableRun (add_sample, add_row, finish), sinks XlsxFile, CsvFile, CsvSink and MemoryTable, NumberStyle FlowJo (default) or Full, flowjo_number, LARGE = 500,000. Uses rust_xlsxwriter with constant_memory; calamine and serde_json in tests only.
- FlowJo's own export rules: flowjo-table-export.md. The private check lives in flowgo-wsp: wsp-tables.md.
- Measured with `examples/stream.rs` (measure again before reuse): 1,000 and 100,000 rows of 20 columns both peak at 12.3 MB resident; 100,000 rows take 1.6 s to .xlsx and 0.4 s to .csv.
- `XlsxFile::add_sheet` and `write_sheet_row` write another sheet beside the table's, used for its math (show-math.md).
- Choices: counts are never rounded; CSV carries the same cell text as Excel ("83.0 %"), with CRLF lines and no byte-order mark unless asked; export files are written as "<name>.partial" and renamed at the end.
