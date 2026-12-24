---
paths:
  - "crates/flowgo-gate/**"
  - "crates/flowgo-analysis/**"
  - "tools/reference/gating/**"
  - "crates/flowgo-app/src/gating.rs"
  - "crates/flowgo-app/src/plot.rs"
  - "crates/flowgo-app/src/analysis.rs"
  - "crates/flowgo-app/src/fit.rs"
---

# Gating, statistics and axis scales

Notes in `memory/`. Read the ones that bear on your task:

- `gating-engine.md`: the gate and statistics crate
- `flowjo-gate-rule.md`: which events FlowJo counts in a polygon; read before changing gating or counts
- `flowjo-geomean-rule.md`: geometric mean
- `show-math.md`: the math behind a statistic, and the pattern for other numbers
- `flowjo-gate-docs.md`: other statistics and gate types, from documentation
- `axis-transforms.md`, `flowjo-transforms.md`: axis scales
- `app-unmixed-axis.md`: the default axis of an unmixed dye
- `gating-analysis.md`: gating through the cache
- `gate-journal.md`: undoable gate edits, and gates a sample cannot use (lost parameter)
- `app-gating-plots.md`, `app-axis-autoscale.md`, `app-ux-review.md`: the app commands and default axes
