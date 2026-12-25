# Results that rest on cells off the instrument's scale: lower limits (≥), saturated medians, off scale %

Code: crates/flowgo-app/src/off_scale_results.rs. Which cells are off scale, and the live gate for them: off-scale-cells.md.

## The rule
- A clipped cell reads too low by an unknown amount. A median does not mind as long as such cells read above it: they would be above it with their true light too. So a median with 40% of its cells off scale is right, **if those cells belong in the population**. From half on it is only a lower limit.
- Measured on three private A8 plates (December 2026): off-scale cells below half of a population nearly all read above its median, and taking them as infinitely bright moved no median by more than 2%. Leaving them out moves medians by far more, and is wrong when they are live.
- `Limit`: `at_least` (≥) when the percentile falls among cells off scale, or when cells off scale read below it that could move it from the 50th to the 40th percentile. For other percentiles that margin is 0.2 of the smaller side. A mean: when they hold a tenth of its light. A geometric mean: from 20% of the cells.
- `unsure` (~): the same, for cells clipped by another stain. Their fit is wrong in either direction. What clipped a cell is the stain that sends most light to its clipped detectors, by the cell's own unmixed values. "Brightest row in a clipped detector" is no good: a very bright cell clips detectors where other rows are brightest.
- Worth saying (`WORTH_SAYING`): any limit, or 20% of the cells off scale. Below that nothing is shown.
- Also off scale: an area at the top of its own range, whatever its height.
- All limits are FlowGo's own, set on those plates and one bright stain. On ZE5 files the heights pile up at the very top of their range, so 0.885 of it also takes in cells that are only nearly off scale.

## Where it is said
- Tables: preview rows have `marks`, files have the columns "… | Off scale %" and "… | Off scale limit" beside a statistic that has something worth saying in some row. The numbers themselves do not change and stay numbers. The Tableau layout has both fields always.
- By condition: the share is the mean over the wells; one well's limit is the mean's. A ratio or difference turns the control's limit round (≤), and both together are unsure. A control against itself is never marked.
- The math of a statistic, a mean and a comparison has it as a note.
- `gates.auto.plate` marks a live gate that keeps 20% or more cells off scale, so the well is in "worth a look" (doubtful-gates.md). This comes from the gate's record, without reading events.
- Assistant: preview_table writes it into the cell's text, compute_stats has `off_scale`, check_plate lists `medians_resting_on_cells_off_scale`, limits first.

## Not judged
Viability dyes, autofluorescence rows of the matrix as a cause, scatter, derived parameters, t-SNE and the like; SD, CV and mode; percentages (percent positive leaves such cells out of the control's cut and names samples where they matter: percent-positive.md). A formula column says nothing about the columns it reads. The Statistics panel, heat maps, layouts and qFACS (its gMFI too) do not say it yet, nor does a table saved to a .wsp.
