# Compensation screen (PR 22, PR 24)

- Engine: crates/flowgo-app/src/comp.rs; commands comp.channels, run, apply, assign, remove, list, get. comp.apply is one journal command: it stores the matrix under flowgo-analysis MATRIX_KIND and SAMPLE_MATRIX_KIND plus kind comp.setup (JSON: controls and uses). Any matrix in the model shows in the screen's list.
- Interface: app/src/ui/comp/*, app/src/state/comp.ts, app/src/styles/comp.css.
- A sample that has a matrix gets its compensated parameters (Comp-...) after the file's own in scales.list, plot.frame, stats.compute and the gate commands, so gates on compensated parameters, also from a FlowJo workspace, are counted (crates/flowgo-app/tests/comp.rs).
- Not built: per-cell autofluorescence fit in the screen; editing coefficients.
- One matrix row per stain control: several controls of one stain are not pooled, and with many of them the matrix fails or splits the stain. comp.run adds a note when a stain is named twice.
- The preview shows one line per stain with its grade (`.comp-stain-quality`) and the engine's notes as banners. Grades, pooling and comp.unmix: unmix-plate.md.
