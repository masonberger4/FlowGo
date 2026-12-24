# Single Cells gate: doublets without a gap (flowgo-gate src/doublets.rs)

`AutoMethod::SingleCells`, the second step of `gates.auto.plate`, on a scatter area against the width or height of the same pulse. FlowGo's own rule; FlowJo publishes nothing like it.

## Why
- Where cells differ in size there is no gap between single cells and doublets: the doublets are the far end of one cluster, and an outline at a low level takes them in. On one of two A8 plates gated by hand this kept 11 points too many events in the median well.
- The events the old outline kept and the person left out had 2.1 times the area and 1.6 times the width of the usual cell (A8, area against width), and 1.6 times the area and 1.4 times the area per height on a ZE5: two cells passing together.

## The rule
- An event is taken for a doublet when its area is over 1.5 times the usual one and its pulse is over 1.3 times as long, and over 2.5 standard deviations longer. The length is the width, or area ÷ height. A large single cell is longer too, but a sphere of twice the volume is only 1.26 times as wide. The usual cell is the densest value; the deviation is taken from the side below it, where there are no doublets.
- The outline may not reach such places, but it is a convex outline, so its edge runs aslant across that corner and some doublets stay in.
- The y parameter is a width when its name ends in "-W" or "Width", a height when it ends in "-H". Any other gets the plain outline.
- Other wells are fitted around the outline with the doublets still in it (`Fitted::anchor`). Around the trimmed one, wells of large cells on a plate of mostly small ones were taken for having no cluster and got the shared gate, which cut off 70 points.

## Checked (tests/private_autogate.rs, 384 samples gated by hand, and eight A8 plates gated by a script)
- Single cells as a share of cells, median distance from the hand-drawn gate, before and after: 1.5 to 0.8 and 11.1 to 2.1 points (A8), 1.3 to 1.1 (ZE5).
- The script's gates use another measure, the spectral event width. The overlap with them rose on all eight plates (median F1 0.91 to 0.94 before, 0.92 to 0.96 after), and the events now left out are 1.26 to 1.38 times as long by that measure.

## Open
- Samples of cells of very different sizes, such as blood: a large kind of cell that is no cluster of its own may lose its longest events. Not seen on the plates checked, which hold one cell line per well.
