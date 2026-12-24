# Table editor (PR 60) and tables on Save for FlowJo (PR 64)

- crates/flowgo-app/src/tables.rs. Tables are journal objects of kind "table" (TableRecord JSON). Commands tables.list, create, update, remove, preview, export. A column is a statistic (population as a name path, stat by its stats.compute name, parameter by short name) or a keyword (workspace edit, then the FCS file).
- Preview and export run over a group or every sample, one sample at a time, through flowgo-table's TableRun. Preview stops at 2,000 rows. A missing population, parameter or keyword leaves the cell empty with a reason.
- Interface: app/src/ui/tables/TableEditor.tsx, state/tables.ts. A table whose name already exists is not imported again from a .wsp.
- Save (crates/flowgo-app/src/flowjo/tables.rs): import stores a flowjo.table link per table. An untouched table stays byte for byte; a changed one keeps FlowJo's element with new name and columns, and kept columns keep their TColumn; new tables go over "All Samples". A workspace written whole gets a TableEditor before its LayoutEditor.
- New columns copy the attributes of FlowJo 10.10.1 files: statistic is fj.stat.* for frequencies (and fj.stat.medianabsdevpercent), else the display name; name and identifier are the population's last name (frequencies) or "<Stat> : <label>"; parameterName is "$PnN :: label", or $PnN alone.
- Unverified: FlowJo has not opened a saved file with tables; keyword, ancestor, percentile and Median Abs Dev % column attributes; new tables lack FlowJo's PageSection header and footer. Templates carry no tables.
- One row per condition instead of per sample: app-conditions.md. Formula columns: app-tables-formulas.md. Tableau: app-tables-tableau.md.
