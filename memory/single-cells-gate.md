# Single Cells gate: doublets without a gap, small cells on a plate of large ones (flowgo-gate src/doublets.rs, src/auto.rs)

`AutoMethod::SingleCells`, the second step of `gates.auto.plate`, on a scatter area against the width or height of the same pulse. FlowGo's own rule; FlowJo publishes nothing like it.

## Why
Where cells differ in size there is no gap between single cells and doublets: the doublets are the far end of one cluster, and an outline at a low level takes them in (11 points too many events in the median well of one hand-gated A8 plate). Those events had 1.6 to 2.1 times the area and 1.4 to 1.6 times the pulse length of the usual cell: two cells passing together.

## The rule
- An event is taken for a doublet when its area is over 1.5 times the usual one and its pulse is over 1.3 times as long, and over 2.5 standard deviations longer. The length is the width, or area ÷ height. A large single cell is longer too, but a sphere of twice the volume is only 1.26 times as wide. The usual cell is the densest value; the deviation is taken from the side below it, where there are no doublets.
- The outline may not reach such places, but it is a convex outline, so its edge runs aslant across that corner and some doublets stay in.
- The y parameter is a width when its name ends in "-W" or "Width", a height when it ends in "-H". Any other gets the plain outline.
- Other wells are fitted around the outline with the doublets still in it (`Fitted::anchor`). Around the trimmed one, wells of large cells on a plate of mostly small ones were taken for having no cluster and got the shared gate, which cut off 70 points.

## Which cluster of a well (`main_outside`, `fit_singles_kind` in src/auto.rs)
- The samples together settle one outline, and a well takes its parts that peak inside it. On imaging side scatter the single cells of small cells lie outside that outline and their doublets inside it, so the gate kept the doublets, or the well got the shared gate without a mark. Which cells the outline goes around can turn on half of the events.
- So a well's densest cluster, when it holds more than half of its events and peaks outside the outline, is its single cells (`AutoFit::apart`, said in the gate's record). This needs no plate map.
- A well with under 500 events gets the gate of its cell line in the plate map, when the line has 500 in all (`AutoFit::of_kind`), else that of the plate. Without a map only `KeepsLess` marks it.
- A well with 500 or more events and no such cluster has the shared gate and is marked (`Check::NoneOfItsOwn`).

## Checked (tests/private_autogate.rs, 384 samples gated by hand, and eight A8 plates gated by a script)
- Single cells as a share of cells, median distance from the hand-drawn gate, before and after: 1.5 to 0.8 and 11.1 to 2.1 points (A8), 1.3 to 1.1 (ZE5).
- The script's gates use another measure, the spectral event width. The overlap with them rose on all eight plates (median F1 0.91 to 0.94 before, 0.92 to 0.96 after).
- Which cluster (December 2026, fifteen private plates of raw files, side scatter imaging area against width): the 55 wells of two lines that kept 7 to 26% of their cells keep 68 to 91%, as when each line is gated alone. Plates cut to every second column: 36 wells more than 10 points off the whole plate before, 2 after. The hand-gated samples above did not change at all.
- On FSC-A against FSC-W hardly any well changes, only some with few events. Those of one plate moved away from the script's gates (10 to 17 points, 6 wells) and those of another towards them (12 to 4, 4 wells).

## Open
- One line of large cells keeps about 94% with its plate and 77% when gated alone. Which is right is not known.
- Samples of cells of very different sizes, such as blood: a large kind of cell that is no cluster of its own may lose its longest events. Not seen on the plates checked, which hold one cell line per well.
