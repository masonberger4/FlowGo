# Cells off the instrument's scale (saturated, clipped): the unmixed dye fails, and the live gate reads it apart

flowgo-comp src/own_light.rs (the reading), flowgo-app src/off_scale.rs (the live gate). Measured in December 2026 on eight private A8 plates (44 detectors, one bright stain and a viability dye).

## How to see them
- By the height, not the area: heights (-H, $PnR 65536) pile up at 60,000 to 63,000, while the areas of the same pulses go on growing far below their $PnR of 2^31. The limit is 0.885 of a height's range; without a height, the top of the area's own range.
- The A8's marks (SaturatedChannels, bits in auto-compensation.md) name nearly the same cells per detector.

## What goes wrong
- The clipped color no longer looks like the stain. Least squares makes up the difference with the other rows: the dye reads minus millions, and a gate on "little dye" keeps such a cell whatever its state.
- Fits without the clipped detectors, or with weights, fail too. With so much stain, a small error of its row in the dye's detectors is more light than the dye gives off, and rows were off by up to 0.17 where the stain in truth sends almost nothing.
- Tested on made-up cells: the light of a stain, as measured, added to dye-only cells of known state and clipped. The gate on the unmixed dye kept 89 to 100% of the dead ones on six plates. Made-up cells built from the matrix's own row hide the problem.

## What the live gate does
- `gates.auto.plate` looks for such cells in the live gate's parent. From 1% and 20 cells of a sample on, it places the live gates of all samples with that matrix on a derived parameter "…, off-scale cells corrected": the unmixed dye, and off scale a weighted sum of the dye's own detectors plus a share of the scatter. Unmixed values and matrix stay as they are.
- `own_light::read` finds those detectors in the off-scale cells (their light must not grow with the stain) and learns the weights from cells on scale, whose state is known. The values are for telling live from dead, not an amount of dye to report.
- Where no detector is left, the cells get the value 1e9: they are left out, counted, and the person is told.
- An earlier corrected dye is used again when it parts the cells on scale as well and puts 95% of the off-scale cells on the same side (`same_side`), so plates do not each add one. Agreement on scale alone is no proof: readings that kept 14 and 25% of the off-scale cells agreed on scale to 0.4 points.
- On the made-up cells it keeps 1 to 17% of the dead and 73 to 99% of the live ones. The live ones lost are mostly the very brightest. Cells on scale changed side in up to 1.5%, on the plates where off-scale cells had moved the line before.

## Limits
- Very bright cells on scale are read from the unmixed dye. What kept dead ones there, and what is left of it: bright-cells-dye.md.
- The constants in own_light.rs were set on these same eight plates and one bright stain.
- Spectral matrices only: a square one leaves a dye no detectors of its own. Not tried on another instrument.
- If the stain reaches no detector on scale, how much each cell holds cannot be judged, and the dye counts as not readable.
- The stain itself still reads too low by an unknown factor. What that does to a median and how FlowGo says it: off-scale-results.md.
- A live gate drawn by hand, or placed for one sample with the Auto gate tool, is on whatever axis the person chose.
- A .wsp file gets the gate on the unmixed dye and the save says so. Read back, half to nearly all off-scale cells were then in Live; the cells on scale were the same ones.
