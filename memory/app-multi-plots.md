# Several plots at once (PR 77)

- The "Plots shown" select above the plot chooses One plot, Gating path or All wells (`plot.mode` in app/src/state/store.ts). Code: app/src/plot/steps.ts, app/src/plot/PlotTile.tsx, app/src/ui/MultiPlots.tsx, app/src/styles/tiles.css. Tests: app/tests/steps.test.ts, app/e2e/tiles.spec.ts. Described in app/README.md.
- The engine is unchanged; tiles use the bins argument of `plot.frame`.
- A tile loads only when scrolled near, four at a time, and has a canvas only while near.
- All wells covers samples with the same plate and parameters, or the selected samples when several are selected.
- The well comes from the file, or else from the start of the file name, as in the heat map. A sample with no well, or a doubled well, gives a plain list instead of the plate grid.
- Each sample keeps its own axis scale. There are three fixed tile sizes.
- Not built: gate drawing on the small plots, a fit-to-window size, export of the grid.
- Tried on made-up data only.
