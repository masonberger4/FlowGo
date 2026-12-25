---
name: flowgo-results-table
description: Make and export a table of counts, percents, medians.
---
# Build a results table

Use this for counts, percentages and stain medians, one row per sample or one per condition. The samples must be gated first.

## Steps

1. Pick the samples: `plate: "<plate>"`, `group: <id>` or `name_contains: "<text>"`. Below, PICK stands for that argument.
2. Call `results_table` with PICK and a `name`. It has what a plate map says each sample holds, the count and percent of parent of every population, and the median of every stain in the innermost populations. Use `stat: "geometric_mean"` if the person asks for gMFI or a geometric mean.
3. Read `notes`. Pass on any that say stain columns are missing or are detector values.
4. Call `preview_table` with `id: <table>` and PICK. Without PICK the rows are every sample of the workspace. The reply is one page: when `next_offset` is a number and you need the other rows, call it again with that number as `offset`. `summary_of_all_rows` holds the Mean and SD of the whole table, not of the page. If the reply has `off_scale`, some numbers rest on cells too bright for the instrument: pass on what it says, and never report a number with `≥`, `≤` or `~` without its sign.
5. To save it, ask for the path unless the person gave one, and call `export_table` with `id: <table>`, the same PICK and `path`, a full path ending in `.xlsx` or `.csv`. Add `math: true` for a second sheet with the formula and inputs of every number (`.xlsx` only), or `layout: "tableau"` for a table Tableau reads.

## One row per condition

When the person wants replicates averaged, or stains set against a control, and a plate map is set (`list_samples` with `fields: ["plate_map"]` shows it):

1. Ask which value marks the control, such as the isotype, and whether some stains have another one. Do not guess it from the names.
2. Call `results_table` with PICK, a `name`, `by: ["Cell line", "Stain"]`, `control_column: "Stain"` and `control: "<value>"`. `controls: {"<stain>": "<its control>"}` gives a stain its own, null none. `compare_as: "difference"` subtracts instead of dividing. Counts and percentages are compared only with `compare_counts: true`; use it when the person asks for that. Leave the control out for mean, SD and n only.
3. Read it with `preview_table` and pass on its `problems`: they say which conditions have no control, which samples were left out because they have none of the gates, and where a ratio is left empty because the control is not above zero or the stain is below it.
4. The mean, SD and n are of wells. With `n` 1 there is no SD. A ratio does not say whether a difference is significant.

## Percent positive

When the person wants to know how many cells are positive, and a plate map says which wells are the control:

1. Ask which value marks the control, unless you know it from the steps above.
2. Call `gate_positive` with PICK, `control_column: "Stain"` and `control: "<value>"`, before `results_table`. `controls` works as above. Each sample gets a gate that begins at the 99th percentile of its control's cells.
3. Pass on its `notes`: which controls are doubtful, and which samples got no gate. When they say that more samples would have a control without one of the columns, ask the person whether that is right, and call it again with `within: ["Cell line"]`, the columns that are left.
4. Call `results_table`. The percentage stands after the median of its stain. Report both: the percentage does not say how bright the cells are, and against a control with a bright tail it reads too low.
5. When the notes name controls with a bright tail, tell the person that the gates can begin at the main group of those controls instead (`leave_out_tail: true`). The tail then counts as positive in the control too, so compare each percentage with the control's own. Do it only when the person agrees, for all plates that are compared.

## Other columns

When the person wants columns that `results_table` does not make, call `create_table` with `columns` such as:

```json
[
  { "kind": "statistic", "path": ["Cells", "Single Cells", "Live"], "stat": "freq_parent" },
  { "kind": "statistic", "path": ["Cells", "Single Cells", "Live"], "stat": "geometric_mean", "parameter": "SHORT_NAME" },
  { "kind": "keyword", "name": "$WELLID" }
]
```

`path` lists the population names from the top. `parameter` is the `name` that `sample_parameters` shows, not its label.

## Do not

- Do not calculate a mean, ratio or percentage yourself. Take it from a tool, and use `show_math` when the person asks how a number came about.
- Do not fill in an empty cell. It means the sample has no such population or parameter. Say so.
