# Gating tree and statistics panels (app/src/ui; PR 20)

- GateTreePanel.tsx, StatsPanel.tsx and helpers, app/src/styles/panels.css, app/e2e/tree.spec.ts. store.ts has copyGatesTo(ids); loadTree keeps the picked and shown populations by id within one sample. Detail: app/README.md, "The gating tree and statistics panels".
- The chosen statistics parameters are kept by name in local storage, not in the workspace.
- Rename and delete act on the picked population, from the panel head, keys or right-click. There is no delete button on a row: one shown on hover deleted a population by accident in a test.

## Percent and count in the sample list (PR 84)
- With a population picked, SampleList.tsx shows its percent of parent and count for every sample in place of the events. app/src/state/shares.ts (`SharesStore`) asks `plate.heatmap` for both, eight samples at a time, again after every workspace revision.
- The engine's `plate.far` (crates/flowgo-app/src/plate_far.rs) is handed those percents and marks a sample more than 3.5 robust standard deviations (median absolute deviation) and more than 2 percentage points from the median of the samples with its plate and parameters, at least five of them. The limits are Claude's choice. "Why … is marked" on a right-click opens `math.far`, which reads the plate's percents again and gives each step from the same code.
- A sample without the population shows a dash and sorts last both ways.

## Offer to apply a moved gate (PR 84)
- `editGates` sets `moved` in store.ts; MovedGate.tsx shows the offer in the line under the plot, so the plot does not move. Undo, redo, applying and ✕ clear it. Not offered to a sample in a synchronized group, nor for a gate newly drawn.
- It copies all gates and scales of the sample over those of the targets, also where a plate holds samples with another gating tree.

## Lessons
- A stylesheet imported by a component loads before app.css (main.tsx imports App first), so an override must win by selector.
- Browser test files share one engine and run in name order, so a new spec makes its own workspace with workspace.create and closes it at the end.
