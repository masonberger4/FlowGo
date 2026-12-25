# Dye of very bright cells: a steady reading off scale, and dead cells kept on scale

Goes with off-scale-cells.md. Measured in December 2026 on eight private A8 plates.

## Off scale: why the weights are held back (`steady_weights` in flowgo-comp src/own_light.rs)
The detectors of one dye look alike, and light per scatter is huge in a cell with next to no scatter: on one plate 50 cells of 40,000 held about a fifth of the sum of squares. Plain least squares then gave other weights for each half of the events, and that plate kept 12, 26 and 25% of its off-scale cells (all events, each half); medians of the stain moved by over half in 21 of 51 wells. Now 14, 14 and 14%.
- It takes both: the top 1% by light per scatter left out, and a ridge of 0.003. Tried in the engine on that plate: without the ridge 19, 25 and 25% of the off-scale cells, with a ridge of 0.0003 14, 24 and 20%.
- The price is some of the brightest live made-up cells: 4 and 5 points fewer kept on two of eight plates, with about as many dead ones kept as before or fewer on most plates.

## On scale: dead cells kept (open)
Cells on scale are gated on the unmixed dye, however bright they are.
- When every control of the stain also carries the dye, the stain's row keeps some of the dye's light: up to 0.17 in the dye's detectors, where the stain in truth sends almost nothing. Unmixing then takes that much too much off, the dye of the brightest cells reads too low, and dead ones are kept as live.
- Seen in 5 wells on four plates, those with the most stain: 22 to 75% live, where the dimmer wells of the same cell line on the same plate had 0 to 22%. With a row that is zero in the violet detectors V1 to V8 they had 1 to 7%. These wells are not marked.
- That light in the row also changes with the events. On the plate with the most bright cells, 1 and 7 of about 50 wells with 100 or more live cells still move the stain's median by over half with either half of the events. Random halves under a gate that stays put move 2 or 3.
- A bright control of the stain without the dye would avoid it. Not built: a row corrected from the brightest cells, or the off-scale reading used for very bright cells on scale too.
