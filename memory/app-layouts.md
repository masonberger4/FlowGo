# Layouts screen (PR 28) and batch layouts (PR 30)

- app/src/state/layouts.ts (LayoutStore), app/src/ui/layouts/, app/src/styles/layouts.css; tests app/tests/layouts.test.ts and app/e2e/layouts.spec.ts.
- The page is an img of layouts.render at scale 2 with a box per item; a drag or corner resize sends one layouts.update on pointer up; item ids are chosen by the interface (highest + 1); a text item's y is its baseline.
- Choices: a new plot is a 216 point histogram overlay of the selected samples (up to 12) on the first parameter; eight fixed layer colours; dpi 72, 150, 300, 600; fields store on blur or Enter, so one edit is one undo step.
- Not built: arrow-key nudging, page size editing.

## Gates on plots
- `PlotItem.gates` (check box "Show gates and percentages"): the gates drawn out of the population a layer shows, when they are on the plot's parameters. On for a new plot and for make_layout. A page stored without the field, and one read from a FlowJo workspace, has none, so old pages look as before. The switch is not written to FlowJo; whether a .wsp says that a chart shows gates is unverified.
- Shares are `of_parent` of gates.tree, written by `percent_text` (gate_marks.rs), which must stay the same as `formatPercent` in app/src/ui/gateTree.ts. JavaScript rounds an exact tie up and Rust to even, hence `fixed`. The gate picture for the assistant (plot.picture) uses the same words.
- Overlays: a gate at the same place in every layer is one black line; one that differs is drawn per layer in the layer's colour. Each layer has its own share, in its colour. How FlowJo shows gates on an overlay is unverified.
- An inverted gate is dashed, as on the gating screen. A quadrant is drawn as its four rectangles.

## Batch over a group
- layouts.batch { id, group, path, dpi?, arrange pages|grid, columns? }; layouts.render takes an optional sample; Layer has an optional control flag.
- On each sample's page every non-control layer shows that sample with the population of the same name path; a sample lacking it loses that layer and gets a warning. Pages: one image per sample named <stem>-<n>-<sample>. Grid: tiles cut to the items' extent, split into further images at the 30,000 pixel limit. One page or sheet is in memory at a time.
- Choices: group and arrangement are not stored in the layout; text items are not substituted per sample. Not built: iteration by keyword value.

## Made by an agent (make_layout, show_layout, list_layouts; PR 111)
- assistant/layouts.rs. The agent names samples, a population path and parameters (a name or a label; a label that a detector and its unmixed result share means the result). FlowGo sets the rest: overlay (at most 12 histograms), grid, or plate (each plot at its well, empty leading rows and columns dropped), at most 96 plots. The page grows past Letter from four columns on. One undo step (`create_filled_layout`).
- show_layout gives plots_with_gates, so that a model that cannot see the picture notices when the population asked for has no gates on those parameters.
- list_layouts tells what is on each page and not its items: a plate's page has two hundred, and the reply was cut in the middle.
- Not built: changing a layout through the connection (undo and make it again), repeating one over a group.
