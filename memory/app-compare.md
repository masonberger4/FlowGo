# A control behind the plot

- `plot.frame` with `control` counts another sample's events on the scales and in the gates of `sample`, all its gates, parents included (`Sampled::gated_as`, `Session::control_frame` in crates/flowgo-app/src/analysis.rs). The control's own gates and scales are not used, and parameters are matched by name. The header then has `control` and `gates` (count and percent of parent of each gate).
- The evaluation is cached under the key `<sample>|control`, so that it and the control's own evaluation do not replace each other.
- Interface: app/src/ui/Compare.tsx (button, list, both percents), `behind` of PlotSurface and paintPlot, `plot.control` in the store. One plot only. Test: app/e2e/compare.spec.ts.
- A count histogram's axis grows to the taller of the two; percent of peak measures each by its own peak.
- The tools row has no spare width at 1366 px: the Compare button takes what is left and cuts a long name. The system font is wider on some computers (CI's was), so the lists in the row have set widths and the test repeats with a wide font.
- The last counts of the control stay on show while new ones load only if axes and population match (`fitsBehind`).

## Lessons
- Do not add a native select of samples to the main screen: its `option` elements match `getByRole("option", { name })`, which most browser tests use to pick a sample. AxisPicker makes its options only while it is open.
- In AxisPicker the highlighted row is worked out while rendering. Set in an effect, it lagged and Enter right after typing was lost.
