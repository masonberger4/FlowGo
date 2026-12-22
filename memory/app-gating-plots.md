# Gate, scale, plot and statistics commands in the app (PR 18)

- Commands gates.tree, gates.add, gates.edit, gates.rename, gates.remove, gates.copy, scales.list, scales.set, plot.frame and stats.compute (table in crates/flowgo-app/src/api.rs; modules gating.rs and analysis.rs).
- A plot frame is a 512 by 512 grid or a 256-bin histogram, in even steps of the axis as drawn, with each axis's ticks and curve in the header. Interface contract: app/README.md, section "Plots, gates and scales".
- The default scale rule is `ScaleSpec::default_for` in gating.rs. A gate's axes get their default scales stored with the first gate.
- Measured on a synthetic 1,000,000-event file with crates/flowgo-app/examples/plotbench.rs (measure again before reuse): two-parameter frame 8 to 13 ms, histogram 2 to 5 ms, two-gate tree about 35 ms.
- Lesson: two samples with the same content are one sample (same source id), so a test that needs two must change a data byte or use two fixtures.
