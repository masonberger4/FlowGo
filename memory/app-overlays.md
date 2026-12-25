# Overlays by condition: one overlay per cell line with a curve per stain, for a plate in one step

- Code: crates/flowgo-app/src/overlays.rs (command layouts.overlays), assistant `overlay_conditions` (assistant/layouts.rs, skill flowgo-layouts). Interface: app/src/ui/layouts/Overlays.tsx, `startOverlays` in app/src/state/conditions.ts, the button "Overlays by condition…" on the Layouts screen. Tests: crates/flowgo-app/tests/conditions.rs, app/tests/tables.test.ts, app/e2e/overlays.spec.ts.
- What a well holds comes from its plate map (app-plate-map.md), in the order the tables by condition use (`levels` in conditions.rs). Any keyword works through the engine; the screen lists plate-map columns only.
- The result is an ordinary layout: plots, titles and a key of colored texts at the top. Nothing stores that it came from conditions, so **it does not follow a later change of the plate map**: make it again.

## Choices
- Every well keeps a curve of its own. Wells that hold the same share a color and are not added together, so a well that differs from its replicates is seen. Their labels carry the well.
- A value has one color on the whole page. The control is grey (no palette color) and first, so behind. At most 12 values, the size of the palette; more are refused and not given a color twice.
- One column for the plots gives a grid. Two give a table, a row per value of the first and a column per value of the second; a combination no well holds stays empty. A second column with one value gives a grid, since the page would be one plot wide.
- Sizes come from `set_out` in assistant/layouts.rs. The key moves the plots down, so change_layout takes the page for one a person arranged and moves nothing when a plot is removed. That is wanted: closing up would break a table's rows.
- The notes say what the picture cannot: samples left out, plots without the control, other plate-map columns in which wells of one curve color differ, and curves of fewer than 100 events (the limit is a choice). Percent of highest makes a curve of ten events as tall as one of ten thousand.
- Counting those events reads the page's data once; it is kept for the picture that follows (layout-limits.md).

## Checked
- Two A8 plates of 96 wells (private, December 2026): each curve's color and plot agree with the plates' own table, for every sample drawn. A page is made in 0.1 s and drawn in 0.2 s, release build.

## Not built
- One curve for all replicates together, a control of its own per value (the tables have it), dot plots by condition, following the plate map. How FlowJo's iteration by keyword value compares is unverified.
