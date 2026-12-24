# Auto gating (flowgo-gate src/auto.rs; app in PR 25)

- FlowJo's Autogate tool works on bivariate plots: hovering shows a candidate outline from the equal-probability contour algorithm used for contour plots, and one click makes an ordinary polygon gate (https://docs.flowjo.com/flowjo/graphs-and-gating/advanced-gates/gw-autogate/). The page does not say whether it works on histograms or refits per sample.
- Engine: cluster outline, FlowJo-style contour through a clicked point, tilted live/dead split; auto_gate, auto_gate_chain, and auto_gate_each for per-well fits; `GateError::AutoGate`. A contour point outside the plot clamps to the edge cell and can still return an outline.
- App (crates/flowgo-app/src/auto.rs): gates.auto.preview returns the contour outline under a point without storing it; gates.auto.plate places cells, single cells and live per sample as one undo step and lists skipped samples with reasons. Parameter guessing: app/src/plot/plateGates.ts. Interface: app/src/plot/AutoPlate.tsx. "Plate" means the samples sharing the focused sample's plate and panel.
- flowgo-analysis command AddChain (population.chain): a nested series of populations in one command, because a new population's id is only known once it is added.
- Private check: `FLOWGO_GATE_CASES=<cases.json> cargo test --release -p flowgo-gate --test private_autogate -- --nocapture`.
- Lesson: fitting each well from scratch lands on the wrong population in sparse or mostly-dead wells. Fit the pooled plate first, then refit each well around that result.
- Open: no setting in the interface for how tight a plate's gates are.
- Known failure (found with show_plot, not fixed): where small debris is denser per bin than a wide cell cluster, the cells step settles on the debris, keeps only a small share of the events and nothing flags the well. A sudden low percent of parent next to the plate's other wells is the sign.
