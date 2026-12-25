# Medians that hang on the unmixing: a live gate marked because 1% of a stain in the dye would move them

Code: crates/flowgo-app/src/unsteady.rs, called by `gates.auto.plate`. Why about 1% of a bright stain ends up in the viability dye, or is taken off it, and why the matrix is not corrected for it: bright-cells-dye.md.

## The rule
- Each live gate on an unmixed dye per scatter is asked again with 1% of a stain more and 1% less in the dye. It is marked when the median of that stain in the gate moves by over half of itself, and by at least 2% of the length of its axis: near zero, half of a median is noise.
- Gates and values stay as they are. Which answer is right cannot be told from the cells; a bright control of the stain without the dye would tell.
- Only the stain's own median is asked, one stain at a time. The one that moves most is named.
- Cells off the instrument's scale keep their side: their dye is not the unmixed one (off-scale-cells.md).
- Gates that keep under 100 events are not asked. They are named for that already.
- The reason has percentages and no medians, so that check_plate can group the wells.
- All limits are FlowGo's own, set on the plates below and one bright stain.

## Checked (December 2026, eight private A8 plates)
- On the plate where most live cells are very bright it marks nine of 66 wells, seven of which had no mark. On the seven others none.
- The whole job, unmixing included, on each half of that plate's cells: seven wells moved their median by over half in one half or the other, and six of them are marked. The three marked wells that did not move can still move with another matrix.
- Exports and gates are the same as before, and gating takes no longer.

## Limits
- The mark is kept with the gate when it is placed. Gates placed by an earlier FlowGo get it only when placed again.
- A live gate on a raw detector, or on a dye without a scatter on y, is not asked. Nor is one drawn by hand.
