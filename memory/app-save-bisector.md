# Save prompt on close (PR 39) and bisector gate (PR 40)

## Save prompt
- A .flowgo workspace has no save step, so "unsaved" means changes since the workspace was last imported from or saved as a .wsp. The interface keeps that revision in localStorage, keyed by the workspace path (app/src/state/unsaved.ts). The box is app/src/ui/SaveOnClose.tsx. A workspace never tied to a .wsp closes without asking.
- Host methods onCloseRequested and closeWindow; the Tauri capability core:window:allow-destroy. The dev host exposes window.flowgoRequestClose and window.flowgoClosed for browser tests.

## Bisector gate
- gates.add takes {type:"bisector", x, y|null, split}. On a histogram it makes two adjacent range gates, as FlowJo's documentation describes. On a 2D plot it makes two rectangles open along the other parameter; shift-click splits top from bottom. The halves are grouped as one gate in app/src/plot/shapes.ts (plotGates).
- flowjo.save writes a rectangle side open at both ends as a one-dimension range gate, so a 2D bisector comes back into FlowGo as range gates, which show only on the histogram.
- Unchecked against FlowJo: halves named "<stain or param>-" and "<...>+", with "-1" added when a sibling has the name; how FlowJo displays the 1D halves.
