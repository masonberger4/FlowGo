# Show the math: formula, inputs and steps behind a derived number

Click a number in the statistics panel or the table preview to open its math. Built for every statistic, table cells, formula columns, the Mean and SD rows, one event's compensated, unmixed or derived value, and the numbers of the qFACS and LEGENDplex screens.

## The pattern, for the next kind of number
1. The engine that computes the number also gives its working, from the same code, never from a second version of the formula: `Evaluation::work` (flowgo-gate/src/work.rs), `formula::explain` and `explain_summary` (flowgo-table), `BoundFormula::work` (flowgo-analysis), `well_work` and `fit_row_work` (flowgo-qfacs/src/work.rs), `analyte_work`, `sample_work` and `Curve::read` (flowgo-legendplex).
2. crates/flowgo-app/src/math.rs writes the working as one `Math` (title, place, formula, inputs, steps, result, notes), and a `math.*` command answers it: `math.stat`, `math.table`, `math.event`, `math.qfacs`, `math.legendplex`. Values that read better side by side go in `tables`.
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

## qFACS (`math.qfacs`, math_qfacs.rs)
See app-qfacs.md.

## LEGENDplex (`math.legendplex`, math_legendplex.rs)
See legendplex.md.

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
The per-cell autofluorescence fit (no screen uses it), the curves' points on the qFACS charts, an agent tool for qFACS or LEGENDplex math (the agent cannot run them), heat maps, the counts in the gating tree and sample list, statistics on layouts and in the platforms, and math in an exported table.

Tests: crates/flowgo-app/tests/math.rs (each number against its math, each input against what it opens to), flowgo-gate/src/work.rs (redone from the shown numbers alone), flowgo-comp/src/work.rs, math_qfacs.rs and math_legendplex.rs (every number of a made-up plate, with its steps redone from their text by `math::testing::check`, which a new kind can use), app/e2e/math.spec.ts, qfacs.spec.ts and legendplex.spec.ts.
