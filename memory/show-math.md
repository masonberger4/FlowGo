# Show the math: formula, inputs and steps behind a derived number

Click a number in the statistics panel or the table preview to open its math. Built for every statistic, table cells, formula columns and the Mean and SD rows.

## The pattern, for the next kind of number
1. The engine that computes the number also gives its working, from the same code, never from a second version of the formula: `Evaluation::work` (flowgo-gate/src/work.rs), `formula::explain` and `explain_summary` (flowgo-table).
2. crates/flowgo-app/src/math.rs writes the working as one `Math` (title, place, formula, inputs, steps, result, notes), and a `math.*` command answers it: `math.stat`, `math.table`.
3. The interface wraps the number in `MathNumber` (app/src/ui/math) with that command and its arguments. `MathSheet` shows any `Math`; it needs no change. Add the command to `MathRequest` in app/src/state/math.ts.
4. An input that is derived too carries `open`, the command for its own math. The window goes there and Back.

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
Compensated and unmixed values, autofluorescence removal, derived parameters, qFACS, LEGENDplex, heat maps, the counts in the gating tree and sample list, statistics on layouts and in the platforms, and math in an exported table.

Tests: crates/flowgo-app/tests/math.rs (each number against its math, each input against what it opens to), flowgo-gate/src/work.rs (redone from the shown numbers alone), app/e2e/math.spec.ts.
