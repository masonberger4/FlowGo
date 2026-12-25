---
paths:
  - "crates/flowgo-comp/**"
  - "crates/flowgo-app/src/comp.rs"
  - "crates/flowgo-app/src/controlmap.rs"
  - "crates/flowgo-app/src/map_controls.rs"
  - "app/src/ui/comp/**"
  - "app/src/state/comp.ts"
---

# Compensation and unmixing

Notes in `memory/`. Read the ones that bear on your task:

- `compensation-unmixing.md`: the crate
- `compensation-open.md`: open choices and unverified points
- `auto-compensation.md`: automatic compensation
- `autofluorescence.md`: autofluorescence removal
- `comp-screen.md`: the screen
- `gate-journal.md`: what happens to gates on a result the new matrix does not have
- `unmix-plate.md`: grading and pooling controls, unmixing a plate in one step, control maps
- `map-controls.md`: taking the control wells from the plate map's stain column
- `suggest-controls.md`: finding the control wells from the cells when names say nothing
- `show-math.md`: the math behind one event's compensated, unmixed or derived value
- `dim-stain.md`: a live/dead dye or other dim stain every cell carries
- `dyed-controls.md`: stain controls that also carry the dye, agreement beyond the glow, two stains of one colour
- `wrong-color.md`: a stain whose controls do not have the colour of the dye it is named after
- `unexplained-light.md`: the check of a plate's samples for light no row explains, such as a dye without a control
- `off-scale-cells.md`: saturated cells, whose unmixed dye is wrong, and how the live gate reads it instead
- `bright-cells-dye.md`: why that reading is held back to be steady, and how the dye's light is taken out of the stain's row so that dead bright cells on scale are not kept
- `below-zero.md`: the check for cells that read below zero in the raw data, which makes stain values negative
