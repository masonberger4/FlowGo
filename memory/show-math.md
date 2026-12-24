# Show the math: formula, inputs and steps behind a derived number

Click a number to open its math. Built for every statistic wherever it is shown, table cells, formula columns, the Mean and SD rows, one event's compensated, unmixed or derived value, the numbers of the qFACS and LEGENDplex screens, and those of the cell cycle, proliferation and kinetics windows.

## The pattern, for the next kind of number
1. The engine that computes the number also gives its working, from the same code, never from a second version of the formula: `Evaluation::work` (flowgo-gate/src/work.rs), `formula::explain` and `explain_summary` (flowgo-table), `BoundFormula::work` (flowgo-analysis), `well_work` and `fit_row_work` (flowgo-qfacs/src/work.rs), `analyte_work`, `sample_work` and `Curve::read` (flowgo-legendplex), `cell_cycle::work`, `proliferation::work` and `Curve::range_work` (flowgo-platforms).
2. crates/flowgo-app/src/math.rs writes the working as one `Math` (title, place, formula, inputs, steps, result, notes), and a `math.*` command answers it: `math.stat`, `math.heatmap`, `math.table`, `math.event`, `math.qfacs`, `math.legendplex`, `math.cellcycle`, `math.proliferation`, `math.kinetics`, `math.condition` (app-conditions.md). Values that read better side by side go in `tables`.
3. The interface wraps the number in `MathNumber` (app/src/ui/math) with that command and its arguments. `MathSheet` shows any `Math`; it needs no change. Add the command to `MathRequest` in app/src/state/math.ts.
4. An input that is derived too carries `open`, the command for its own math. The window goes there and Back.

## One event's compensated or unmixed value (`math.event`)
- A population's median cannot be redone from its detectors' medians, so the math is that of one event. Without an event it takes the one at the population's median. Events count from 1, in the order of the file.
- `Unmixer::work` (flowgo-comp/src/work.rs) gives the parts from `Unmixer::apply`; math_event.rs writes them. The detectors are read from the file, as when the cache column is built.
- Ways in: "See the math of one event" on a parameter in the statistics panel, the event values a median or percentile lies between, and "one in the middle" for a mean, SD, mode or geometric mean.
- Autofluorescence removal: value = fit without the autofluorescence rows − Σ amount × what one unit of that row is mistaken for. This holds exactly for least squares, weighted too (work.rs has the test).
- Autofluorescence rows are known by their label only: "AF 1" to "AF 99" or "Autofluorescence". "AF 488" is Alexa Fluor 488. FlowJo's matrix files have no labels, so theirs show as ordinary rows.
- The tables hold values before single precision and before the YETI/ZE5 rescale; the steps show both.
- The elimination that solves the matrix is not shown step by step. The window gives the coefficients and how to check them.

## One event's derived value (also `math.event`)
- Each operation of the formula is a step, on the event's values as plots and gates read them. An input that is calculated too opens to its own math.
- A result that is not a finite number has a step that makes it 0 (unverified against FlowJo, app-derived-params.md).
- `ScaleRow.calculated` tells the interface which parameters have math for one event. Results of t-SNE, UMAP and FlowSOM have none.

## An automatic gate (`math.gate`, auto_record.rs)
Why the gate is where it is, also for a copied one, in the same window: auto-gate-record.md.

## A sample far from its plate (`math.far`, plate_far.rs)
Why the sample list marks it: app-panels.md. Its result is words, not a number.

## qFACS (`math.qfacs`, math_qfacs.rs)
See app-qfacs.md.

## LEGENDplex (`math.legendplex`, math_legendplex.rs)
See legendplex.md.

## Cell cycle, proliferation, kinetics
See platforms.md.

## Where a statistic's math opens
- Statistics panel, table preview, the picked well and the two ends of a heat map, and the percents under a plot with a control: a click on the number.
- Gating tree and sample list: right-click, "See the math". A click on a row there picks it, so the numbers are not buttons.
- `math.heatmap` takes one sample and names the population and parameter as `plate.heatmap` does. The sample list uses it too, since its numbers come from that command.
- `math.stat` with `front` (sample, x, y) counts a control in the gates of the sample in front, on the plot's scales, as the line under the plot does (`Session::behind`). Without it the control's own gates would be used.
- Layouts draw no statistics, so there is nothing to open there.

## Math in an exported table (math_export.rs)
- `tables.export` with `math: true`, the box "With the math": a second sheet, Math, one row per formula, input, step, result and note, with a filter on the header. .xlsx in FlowJo's layout only. Sheet0 stays as it is without the math.
- Hidden columns are explained when the table has a formula. The Mean and SD rows leave out their inputs, which are the column on the first sheet. A note is written once per column, or at every number without a value.
- One level deep: the counts behind a percent are given, not the gates behind the counts, nor the events behind a median.
- Written a sample at a time; a formula that reads another row waits for all of them. Past 1,048,576 rows it goes on in "Math 2" (`XlsxFile::add_sheet`). Measured once in a release build on 4 cores: 48 samples of about 8,000 events by 19 columns, 6,300 rows, 0.8 s against 0.2 s without (the first run, which also read the files).

## Rules kept
- Numbers are text in full (shortest digits that read back the same), so a step redone by hand gives the next number.
- The last step's result is the number on the screen. For a table that is the rounded cell; `result` stays the full value.
- No value: say why in a note, and leave `result` empty.
- What is not checked against FlowJo says so (`NOT_COMPARED`): every statistic but counts, frequencies and the biexponential geometric mean.

## Traps
- The mean is a running mean, so `sum / events` can differ in the last digits. The window says so when it does.
- A formula that reads another row needs every row of the preview; one that does not is computed from its own row only. Rows past the preview's 2,000 are not there.
- The Mean and SD rows use the rounded numbers, as FlowJo does (flowjo-table-export.md); formulas read the full ones.
- `Work` keeps a copy of the population's values for the length of the call, 8 bytes per event.

## Not built
The per-cell autofluorescence fit (no screen uses it), the curves' points on the qFACS charts, an agent tool for qFACS or LEGENDplex math (the agent cannot run them) or the platforms, an agent tool for `math.far` (its table of a whole plate is too long for a reply), and the picked population's percent on a plate well's tooltip.

Tests: crates/flowgo-app/tests/math.rs (each number against its math, each input against what it opens to), flowgo-gate/src/work.rs (redone from the shown numbers alone), flowgo-comp/src/work.rs, math_qfacs.rs and math_legendplex.rs (every number of a made-up plate, with its steps redone from their text by `math::testing::check`, which a new kind can use), math_fit.rs (the same for the three platforms), app/e2e/math.spec.ts, compare.spec.ts, qfacs.spec.ts and legendplex.spec.ts.
