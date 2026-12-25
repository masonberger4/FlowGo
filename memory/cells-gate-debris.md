# Cells gate: debris that runs into the cells, and what other samples settle

Engine: crates/flowgo-gate/src/scatter.rs (`Survey::read`, `Survey::region`, `Plate`). General: auto-gating.md. Tests: `debris_grown_together...`, `dead_cells_with_the_side_scatter...` in src/auto.rs.

- Debris and cells are two clusters on a logarithmic grid. When events of every size lie between them, a sample shows one cluster and seems to have no debris. The outline then settles on the densest spot of the linear plot, which is the debris. Wells of one cell line fell on either side of this by chance, and the brightest wells of a titration read up to 9 times too low.
- Now such a sample is judged by the others. When at least 2 samples (`WITNESSES`) with their cells within 0.2 decades (`ALONE`) show debris, the line goes where this sample's own events thin out between the two, else where the nearest of those samples has it.
- It goes by where the cells lie on the plot, not by the plate map, so it works without a map. Two cell lines that scatter alike can borrow from each other.
- Debris must have half the side scatter of the cells or less (`LIFT`), and not only less forward scatter. One cell line has dead cells at the side scatter of its live ones (0.03 to 0.22 decades apart; debris 0.5 or more on nearly all other samples), which were cut off in some wells and kept in others.
- `OnDebris` is given only when under half of the events lie above the debris. Before, a sample with its highest peak there was marked even when its gate was right.

## Checked (private plates, December 2026)
- Eight plates of 9 to 21 cell lines, 646 wells: against gates placed by a script, wells more than 12 points off the usual distance of their cell line fall from 13 to 2.
- Seven plates with hand-drawn gates: on the half plate with the most such wells the signal of live cells was 0.13 to 1.10 times the one of the hand-drawn gates (1 in 10 below, 9 in 10 below), now 0.81 to 1.11; on another the median goes from 0.83 to 0.93. No half plate that agreed before got worse. On the four older workspaces nothing changes but the ZE5 one, by 0.1 points.
- The limits were set on these same plates.

## Small events that are no cells, though a hand-drawn gate may hold them
On one half plate the small dense group has 2 to 3 times the dye channel's light per side scatter of undyed cells, which the live gate keeps. It is debris:
- It hardly binds antibody: 1.5 to 2 times over a titration in which the large cells change 20 times.
- Its extra light is not the dye. In dyed cells of every brightness the dye gives the same share in the red detectors (0.10 to 0.12 of the violet one) and the blue-violet ones (0.41 to 0.45); here it is 0.01 and 0.18, also in wells without antibody.
A gate drawn by hand around that group is no reference for the cells.

## Not built
- A sample whose joint cluster peaks between the debris and the cells of the others: marked `Elsewhere`, not mended.
- The gate's record does not say that the line came from other samples.
