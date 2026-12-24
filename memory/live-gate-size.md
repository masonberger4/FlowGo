# Cell size (scatter) in the marks of a live gate: dead cells and debris (`check_size` in crates/flowgo-gate src/auto.rs)

Only a sample whose live gate keeps under half of its cells is looked at. The gate itself is placed as live-gate.md says.

- Forward scatter alone does not tell dead from live: in samples with a clear, bright dead group those cells had 0.5 to 1.3 times the forward scatter of the live ones, by the kind of cell. Forward per side scatter does better: it was 0.5 to 1.05 times that of the live cells, on three hand-gated plates as well.
- So the test goes one way. At 0.8 or less the dyed cells look dead (`DyedLookDead`). That is true of somewhat over half of the clear dead groups, and of 1 to 2 in 100 live clusters parted at an arbitrary amount of dye or stain. Above 0.8 it says nothing, and the mark stays `MostlyDyed`: a dead cell need not look smaller.
- `KeepsSmall`: the cells kept have at most half the forward scatter of those left out. Seen as 2 to 8 times smaller, mostly 6: what is left without dye is then probably debris, and all the real cells hold the dye. Halves of one live cluster do not differ that much.
- Of the mostly dyed samples of eight private plates, 4 in 10 look dead, 1 in 10 keep small, half stay open.
- The scatter parameters are taken by name from the series' own gate on both areas (`scatter_area` in crates/flowgo-app/src/auto.rs). Without one, the mark stays as it was.
- A sample with one group on the dye (`Between`) gets nothing from this: there is no second group to compare it with, and kinds of cells differ more in size than live and dead ones do.
