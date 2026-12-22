# Interface review changes (PR 76)

- Default scatter axes whose range is over 2^24 (the A8's 2^31) are fitted to the first four samples of the plate and shared by the plate (`Session::default_spec` in crates/flowgo-app/src/analysis.rs; tests/scatter_axes.rs); not stored until a gate is drawn.
- Gating tree: a single click moves the plot to that gate (store.showGate); a double-click opens the population on the axes of its next gate (store.showPopulation). Plot axes and type live in the store (plot).
- Compensation, qFACS, LEGENDplex, Heat map and Tables open from app/src/ui/AnalyzeMenu.tsx (an "Analyze" button). Browser tests open them through "Analyze" and a menuitem.
- Suggested parameters use isMarker in app/src/state/markers.ts. UMAP still suggests both -A and -H of each detector.
