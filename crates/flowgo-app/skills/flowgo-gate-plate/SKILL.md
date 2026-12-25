---
name: flowgo-gate-plate
description: Gate cells, single cells and live cells on a plate.
---
# Gate a plate

Use this to place the first gates of a plate: Cells, Single Cells, and Live when there is a viability dye. Each gate is fitted to its own well and compared with the rest of the plate. Unmix first if the plate needs it: the Live gate then uses the dye's own amount.

## Steps

1. Pick the plate: `plate: "<plate>"`, or `name_contains: "<text>"` when several plates carry the same plate name. Below, PICK stands for that argument.
2. If the plate holds more than one cell line and has no plate map, ask which wells hold which and set them as the skill `flowgo-plate-map` says, in a column named Cell line. Cell lines take up different amounts of the dye, so each needs a Live line of its own.
3. Call `auto_gate_samples` with PICK only. Leave out `like` and `steps`: FlowGo picks the parameters and says in `steps_placed` which it took.
4. If `notes` says that no Live gate was placed, ask the person whether the samples carry a viability dye and in which detector. If they do, see "Live gate by hand" below.
5. Read `to_check`: gates that do not fit the rest of the plate, in groups by gate and reason, and in `open_first` those that change the results most. Look at the first five of `open_first` with `show_plot`: the sample, `x` and `y` as positions from `sample_parameters`, and `population` as the id of the gate's parent. If you cannot see pictures, call `explain_gate` instead.
6. Tell the person how many gates were placed, how many are marked, and the reasons. Then pass on each sentence in `live_lines.notes`: it holds for a whole cell line, and the samples of that line are not marked for it. Dyed cells count as dead. Leave a marked gate where it is unless the person says how to change it.

## Skipped samples

`skipped` gives a reason for each. "It already has a population named Cells" means it was gated before. Do not remove those gates. Ask the person first.

## Live gate by hand

Call `undo` once, which takes back the gates just placed. If they were placed inside a job, it takes back the whole job: start that job again from its first step. Then call `sample_parameters` for one sample and find the positions of the forward scatter area, its width or height, the side scatter area and the dye. If a parameter with `calculated: true` has the dye's label, use that one. Then call `auto_gate_samples` with PICK, `like: <that sample>` and:

```json
"steps": [
  { "kind": "cells", "x": FORWARD_AREA, "y": SIDE_AREA },
  { "kind": "single_cells", "x": FORWARD_AREA, "y": FORWARD_WIDTH_OR_HEIGHT },
  { "kind": "live", "x": DYE, "y": SIDE_AREA }
]
```

## Do not

- Do not draw or move a gate by eye.
- Do not use a different `tightness` for samples that will be compared.

Next: `flowgo-results-table`, then `flowgo-check-plate`.
