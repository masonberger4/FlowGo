---
name: flowgo-results-table
description: Make and export a table of counts, percents, medians.
---
# Build a results table

Use this for counts, percentages and stain medians, one row per sample. The samples must be gated first.

## Steps

1. Pick the samples: `plate: "<plate>"`, `group: <id>` or `name_contains: "<text>"`. Below, PICK stands for that argument.
2. Call `results_table` with PICK and a `name`. It has what a plate map says each sample holds, the count and percent of parent of every population, and the median of every stain in the innermost populations. Use `stat: "geometric_mean"` if the person asks for gMFI or a geometric mean.
3. Read `notes`. Pass on any that say stain columns are missing or are detector values.
4. Call `preview_table` with `id: <table>` and PICK. Without PICK the rows are every sample of the workspace. The reply is one page: when `next_offset` is a number and you need the other rows, call it again with that number as `offset`. `summary_of_all_rows` holds the Mean and SD of the whole table, not of the page.
5. To save it, ask for the path unless the person gave one, and call `export_table` with `id: <table>`, the same PICK and `path`, a full path ending in `.xlsx` or `.csv`. Add `math: true` for a second sheet with the formula and inputs of every number (`.xlsx` only), or `layout: "tableau"` for a table Tableau reads.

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
