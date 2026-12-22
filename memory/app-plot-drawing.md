# Plot types, scale editor and gate drawing (PR 23)

- Dot, density, contour and histogram painting, the axis scale editor, and drawing and editing of polygon, rectangle, ellipse, quadrant and range gates, in app/src/plot/ and app/src/ui/PlotPanel.tsx.
- The axis pickers take their choices from scales.list, so a sample with a matrix offers its Comp- parameters; the chosen axes are remembered per panel by name.
- The line under the plot stays one line high (app/src/plot/plot.css), because a wrapping hint moved the plot when a tool was picked.
- Tests: app/tests/shapes.test.ts, smooth.test.ts, app/e2e/plots.spec.ts, and app/e2e/synthetic.ts (writes made-up FCS files).
- Measured (headless Chromium, GPU off, synthetic data; measure again before reuse): a redraw of 1,000,000 events takes 27 to 58 ms from choosing a parameter to painted; a change of plot type 4 to 20 ms.
- Choices: contour levels fixed at every 10%; a new gate's default name is "X, Y subset"; the tool returns to the arrow after each gate.
