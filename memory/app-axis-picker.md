# Parameter list on the axis titles, and side panel widths (PR 81)

- There are no X and Y dropdowns. The parameter list (app/src/plot/AxisPicker.tsx) opens from the axis titles, with the button to the scale editor under it. Its sections come from parameterSections in app/src/state/markers.ts. "Unstained and other" starts open when a file names no stains.
- Side panel widths: app/src/ui/PanelEdge.tsx, kept in localStorage (flowgo.panel.widths), not in the workspace.
- "Plots shown" and "Plot type" are select elements, not radios. Browser tests use pickAxis, openScale and axisTitle from app/e2e/axes.ts, and selectOption on those two.
- All wells has its X and Y titles in a row under the plots. Well, plate and event count are hover text on the sample name.
