# Interface review changes (PR 76, 82)

- Default scatter axes whose range is over 2^24 (the A8's 2^31) are fitted to the first four samples of the plate and shared by the plate (`Session::default_spec` in crates/flowgo-app/src/analysis.rs; tests/scatter_axes.rs); not stored until a gate is drawn.
- Gating tree: a single click moves the plot to that gate (store.showGate); a double-click opens the population on the axes of its next gate (store.showPopulation). Plot axes and type live in the store (plot).
- Compensation, qFACS, LEGENDplex, Heat map and Tables open from app/src/ui/AnalyzeMenu.tsx (an "Analyze" button). Browser tests open them through "Analyze" and a menuitem.
- Suggested parameters use isMarker in app/src/state/markers.ts. UMAP still suggests both -A and -H of each detector.

## Closing, keys, empty screens and saving (PR 82)
- Esc: a new screen, window or menu calls `useEscape(open, close)` from app/src/ui/keys.ts. Only the one opened last closes, and a text field with something in it is left first. `small = true`, for menus and small boxes, closes at once. Do not add another window listener for Esc.
- Single-letter shortcuts use `plainKey(event)` from the same file: null in fields and selects, and while anything registered with useEscape is open. The gate tools and their letters are in app/src/ui/gateTools.ts, the "?" list is Shortcuts.tsx, N and Shift+N are in SampleList.tsx.
- Starter tables: `starterColumns` in app/src/state/tables.ts. `stainedMarkers` in state/markers.ts gives one parameter per stain, without -H, -W and embedding results, and with Comp- in place of the raw detector.
- The FlowJo status in StatusBar.tsx reads state/unsaved.ts, which is kept in localStorage.
