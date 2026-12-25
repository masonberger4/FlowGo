---
paths:
  - "crates/flowgo-gate/src/auto.rs"
  - "crates/flowgo-gate/src/scatter.rs"
  - "crates/flowgo-gate/src/viability.rs"
  - "crates/flowgo-gate/src/doublets.rs"
  - "crates/flowgo-gate/src/peaks.rs"
  - "crates/flowgo-app/src/auto_beads.rs"
  - "crates/flowgo-app/src/auto.rs"
  - "crates/flowgo-app/src/auto_record.rs"
  - "crates/flowgo-app/src/live_lines.rs"
  - "crates/flowgo-app/src/live_elsewhere.rs"
  - "crates/flowgo-app/src/off_scale.rs"
  - "crates/flowgo-app/src/unsteady.rs"
  - "crates/flowgo-gate/src/positive.rs"
  - "crates/flowgo-app/src/positive.rs"
  - "crates/flowgo-app/src/doubtful.rs"
  - "crates/flowgo-app/src/gate_copies.rs"
  - "crates/flowgo-app/src/plate.rs"
  - "crates/flowgo-app/src/groups.rs"
  - "app/src/plot/AutoPlate.tsx"
  - "app/src/plot/plateGates.ts"
  - "app/src/state/groups.ts"
  - "app/src/state/doubtful.ts"
  - "app/src/ui/groups/**"
---

# Auto gating and sample groups

Notes in `memory/`. Read the ones that bear on your task:

- `auto-gating.md`: auto gating
- `cells-gate-debris.md`: the cells gate where debris runs into the cells
- `single-cells-gate.md`: the single cells gate and doublets
- `doubtful-gates.md`: the marked gates in the order of what they change
- `off-scale-cells.md`: saturated cells, whose unmixed dye is wrong, and how the live gate reads it instead
- `bright-cells-dye.md`: why that reading is held back to be steady, and how the dye's light is taken out of the stain's row so that dead bright cells on scale are not kept
- `unsteady-medians.md`: live gates marked because 1% of a stain in the dye would move its median
- `off-scale-results.md`: when a median rests on such cells, and how that is said
- `percent-positive.md`: the gate at a control's 99th percentile
- `auto-gate-record.md`: the rule kept with each automatic gate, and where a copied one came from
- `qfacs-bead-gates.md`: the gates on the peaks of a qFACS bead tube
- `live-gate.md`: the live gate on a viability dye
- `live-gate-cell-lines.md`: a live line for each cell line of the plate map
- `live-gate-dyed-lines.md`: a cell line nearly all dyed, and samples whose cells all lie in one group
- `live-gate-few-samples.md`: the line when only one cell line of a plate shows a gap
- `live-gate-size.md`: what cell size adds to its marks
- `app-groups.md`: sample groups
- `app-sync-gates.md`: synchronized gates
- `app-flowjo-groups.md`: groups in FlowJo files
