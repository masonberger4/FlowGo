# Dye of very bright cells: a steady reading off scale, and dead cells kept on scale (dye light in the stain's row)

Goes with off-scale-cells.md. Measured in December 2026 on eight private A8 plates.

## Off scale: why the weights are held back (`steady_weights` in flowgo-comp src/own_light.rs)
The detectors of one dye look alike, and light per scatter is huge in a cell with next to no scatter: on one plate 50 cells of 40,000 held about a fifth of the sum of squares. Plain least squares then gave other weights for each half of the events, and that plate kept 12, 26 and 25% of its off-scale cells (all events, each half); medians of the stain moved by over half in 21 of 51 wells. Now 14, 14 and 14%.
- It takes both: the top 1% by light per scatter left out, and a ridge of 0.003. Tried in the engine on that plate: without the ridge 19, 25 and 25% of the off-scale cells, with a ridge of 0.0003 14, 24 and 20%.
- The price is some of the brightest live made-up cells: 4 and 5 points fewer kept on two of eight plates, with about as many dead ones kept as before or fewer on most plates.

## On scale: dead cells kept, the dye's light in the stain's row (`give_back` in flowgo-comp src/borrowed.rs)
Cells on scale are gated on the unmixed dye, however bright they are.
- When every control of the stain also carries the dye, the stain's row keeps some of the dye's light: 0.03 to 0.17 in the dye's best detector on five of eight plates. In the brightest cells that detector gains only 0.002 to 0.02 of the stain's light, on every plate. Unmixing took the difference off the dye, so dead bright cells read as live: 22 to 75% live in five wells, where the dimmer wells of the same line and plate had 0 to 22%.
- `give_back` compares the top tenth of a control's cells by stain per scatter with the lower half, in the controls at least half as bright as the brightest. Where another, dimmer stain shines and the row claims clearly more than the cells gain, the row gets what they gain. The note of the matrix says so.
- It takes the larger of the gains at the median and at the lowest tenth, because the two groups can hold different shares of dead cells. So it takes out too little rather than too much.
- The stain's own values hardly depend on this: the medians of the same cells moved by 2% at most. The dye's do.

Checked on those plates, before and after:
- The five wells: 1 to 14% live, like the others of their line. Live shares of wells of one line on one plate lie closer together on all five plates that changed, and three plates did not change.
- Against the raw light of the dye's best detector per scatter, which the row does not touch: of the bright dead cells 33 to 79% were kept on the four plates with the fault at its worst, now 0 to 9%. The few bright cells that this light calls live (14 to 900 a plate) are lost more often: 20 and 25% on the two plates with over 100 of them, 3 and 2% before.
- Dye-only cells of known state with stain light added (its color from two other plates): no live cells lost, dead ones kept at 1 million units 15 to 91% before, 2 to 38% after.
- Halves of the events: at most one well of a plate with 100 or more live cells moves the stain's median by over half, except on the plate with the most bright cells, whose row was not changed (1 and 7 of about 50; chance alone gives 2 or 3).

## Left over
- About 0.01 of the stain is still taken off the dye on every plate, those with a clean row too. It matters only where most live cells are very bright: on one plate, giving that back as well would move 23 of 60 medians by over 10% and 6 by over half. Not built: against the raw light, that plate would keep 4% instead of 12% of its bright dead cells but lose 21% instead of 14% of the live ones. Such wells are marked instead: unsteady-medians.md.
- With only a handful of dye-only wells the dye's own row can be poor, and then the light is not found on some plates. The matrix is graded poor there and says so.
- Needs autofluorescence rows. One bright stain and one instrument tried.
- A bright control of the stain without the dye avoids all of it.
