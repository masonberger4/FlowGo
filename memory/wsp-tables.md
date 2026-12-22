# Tables from FlowJo workspaces (flowgo-wsp with flowgo-table; PR 14)

- `Table::definition()` gives TableImport { definition, left_out }; `Workspace::table_samples(&table)` gives the rows in the group's order; `Workspace::group(name)`; `Binder::bind_for_table(sample, parameters, &definition)` adds the scales and parameters of the table's columns. Unknown statistics go to left_out with a reason.
- Private check: `FLOWGO_TABLES="<wsp>|<xls>;<wsp>|<xls>" FLOWGO_WSP_FCS="<folder>;<folder>" cargo test --release -p flowgo-wsp --test private_tables -- --nocapture`. It pairs an export with its table by headers and row names. Every cell must be equal, and is, from the stored statistics and from the FCS files.
- calamine 0.40 reads FlowJo's .xls directly.
- Unverified against FlowJo: keyword, "Freq. of" ancestor and percentile table columns. Formula columns: app-tables-formulas.md.
