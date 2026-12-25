# Results by condition: one table row per condition, against a control (fold change, ratio to isotype)

- Code: crates/flowgo-app/src/conditions.rs (`Conditions` on a TableRecord; reached through tables.create, update, preview and export; `math.condition`), assistant `results_table` with `by`. Interface: app/src/state/conditions.ts, app/src/ui/tables/ConditionsForm.tsx (settings), ConditionsGrid.tsx (the table; how it is laid out: app-tables.md). Tests: crates/flowgo-app/tests/conditions.rs, app/tests/tables.test.ts, app/e2e/conditions.spec.ts.
- A condition is a combination of values of plate-map columns (app-plate-map.md); the engine takes any keyword. The table is first computed per sample, formulas included, and then put together: mean, SD (n − 1), n, and ratio to or difference from the control.
- Unlike the Mean and SD rows of a table per sample, which use rounded numbers as FlowJo does (flowjo-table-export.md), a condition uses the wells' values in full. The screen rounds; files hold full numbers, percentages as numbers.

## The control
- One value of one column (`column`, `control`), looked for among the wells that hold the same in `within`, by default every other column of `by`. All of its wells are pooled, also when they fill several rows.
- `controls` gives a value another control, or none (null): two antibodies of different isotypes on one plate need it. A value that is a control is compared with itself, so it reads 1 or 0.
- The ratio is mean ÷ mean, not a mean of ratios, and has no SD. It is empty when the control's mean is not above zero, which unmixed medians of dim cells often are, or when the condition's own mean is below zero, since a negative ratio says nothing. The reply counts those rows by reason and says to use the difference.

- Counts and percentages are not compared unless `compare.counts` is set ("Counts and percentages too", `compare_counts` for the assistant): how many cells a well gave says little beside another's. The form sets it when a table has nothing else at the moment its control is picked. A table stored before this rule loses those columns until the box is ticked. The Tableau layout keeps the field and leaves it empty.

- A mean or ratio that rests on cells too bright for the instrument is marked: off-scale-results.md.

## Choices
- Rows follow the columns of `by` in order; values go by size when all are numbers, else as the samples have them. Values must match exactly, case included.
- A sample that holds none of the columns is in no row and is counted; one that lacks some makes a row with an empty cell.
- A sample with none of the populations the columns name is left out, on screen, in files and in the math (`table_wells`), so plates that are not gated add no empty rows. The reply counts them and names the conditions that lose their row. All stay when none has any, so that the reasons show, and when a column is over all events, which every sample has. A gate that is there but cannot be used does not count as missing.
- Excel files get a sheet Wells with the values behind the rows, and Math when asked. The Tableau layout has one row per condition and statistic with Mean, SD, n and the comparison as fields.
- Wells of several plates that hold the same are one condition. Choose a group, or have a Plate column in the map, to keep plates apart.
- Save for FlowJo writes such a table as its columns, one row per sample; a table that only got conditions stays byte for byte as FlowJo wrote it.
- Checked on two A8 plates of 96 wells (private, December 2026): 5,472 numbers against a separate script over the per-well export, none differed; 0.2 s for a preview once the plate is gated.

Overlays by condition: app-overlays.md. Percent positive against the same control: percent-positive.md.

## Not built
- Significance tests, SEM, geometric means of wells, normalizing to a control's range, charts; an assistant tool for `math.condition`. How FlowJo's own table annotations compare is unverified.
