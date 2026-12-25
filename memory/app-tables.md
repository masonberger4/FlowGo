# Table editor (PR 60) and tables on Save for FlowJo (PR 64)

- crates/flowgo-app/src/tables.rs. Tables are journal objects of kind "table" (TableRecord JSON). Commands tables.list, create, update, remove, preview, export. A column is a statistic (population as a name path, stat by its stats.compute name, parameter by short name) or a keyword (workspace edit, then the FCS file).
- Preview and export run over a group or every sample, one sample at a time, through flowgo-table's TableRun. Preview stops at 2,000 rows. A missing population, parameter or keyword leaves the cell empty with a reason.
- Interface: app/src/ui/tables/TableEditor.tsx, state/tables.ts. A table whose name already exists is not imported again from a .wsp.
- Save (crates/flowgo-app/src/flowjo/tables.rs): import stores a flowjo.table link per table. An untouched table stays byte for byte; a changed one keeps FlowJo's element with new name and columns, and kept columns keep their TColumn; new tables go over "All Samples". A workspace written whole gets a TableEditor before its LayoutEditor.
- New columns copy the attributes of FlowJo 10.10.1 files: statistic is fj.stat.* for frequencies (and fj.stat.medianabsdevpercent), else the display name; name and identifier are the population's last name (frequencies) or "<Stat> : <label>"; parameterName is "$PnN :: label", or $PnN alone.
- Unverified: FlowJo has not opened a saved file with tables; keyword, ancestor, percentile and Median Abs Dev % column attributes; new tables lack FlowJo's PageSection header and footer. Templates carry no tables.
- One row per condition instead of per sample: app-conditions.md. Formula columns: app-tables-formulas.md. Tableau: app-tables-tableau.md.

## A table by condition on screen
- A table by condition opens with its settings folded away (`settings` in state/tables.ts), one per sample with them open. The table editor fills the window for both.
- `arrange` in state/conditions.ts saves width on screen only; files keep every column. One heading per statistic without the populations above it, n once as Wells where it is the same, no SD column when no condition has one, no Control column when every row has the same (the line above names it).
- The headings are one sticky `thead`; the columns of what the wells hold stick as far as half the width, with offsets measured after layout.
- A plate of 126 conditions and 8 statistics at 1600 by 950 (December 2026): 24 rows and 18 of 19 number columns in view, where the editor showed one row and two columns of a like table before.
- Styles: flowjo.css loads after tables.css, so a rule here needs one class more than the `fj-` rule it changes.
