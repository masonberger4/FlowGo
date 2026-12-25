# Live gate: live and dead cells on a viability dye (flowgo-gate src/viability.rs)

`AutoMethod::Live`, the third step of `gates.auto.plate`. It keeps the cells with little dye for their scatter: the line is one ratio of dye to scatter, so on a plot with a biexponential dye axis it curves. FlowGo's own rule; FlowJo publishes nothing like it.

## Why the ratio, and why not the plot's axis
- Live cells take up a little dye and dead ones much more, both in proportion to size. On the dye alone, large live cells and small dead ones overlap; the ratio parts them. Seen on every private plate looked at: two instruments, raw and unmixed dyes.
- After unmixing, live cells lie around zero. A biexponential axis that is narrow there shows them as two clusters with a dip at zero. The first version fitted on the plot's axis and took that dip for the gap between live and dead, or cut the lower half off. Never look for clusters on a display axis that is narrower around zero than the cells' own spread.
- So the ratio is put on an inverse hyperbolic sine axis whose linear part is as wide as the densest cluster of the plate's middle sample.

## How a plate is fitted
- Each sample's own gap comes first. The median of those gaps is the plate's. A sample without one is looked at again for a shallower gap near the plate's, then takes the plate's (`Placement::Shared`, `borrowed` in the reply). When too few have a gap and all of them pooled show none, the gap of one cell line places the line for all: live-gate-few-samples.md. When there is none of that kind either, the line sits 3 deviations beside the cluster (`Placement::Spread`, `lone`). Is that cluster away from zero, nothing in these samples says whether it is live or dyed (`Check::OneGroup`), and other samples of the workspace are asked: live-gate-dyed-lines.md.
- Samples whose cell line the plate map names borrow from their own cell line first: live-gate-cell-lines.md.
- The line never goes below zero dye. Clusters far below zero are cells another stain has driven off the instrument's range; they are not taken for the live ones. Where a plate holds many, the gate is placed again on a corrected dye: off-scale-cells.md.
- A y axis that is neither linear nor logarithmic is no scatter, and the line is then one amount of dye.

## Marks (`Check`)
- `MostlyDyed`: the gate keeps under half of the cells. `Between`: one cluster within 2 deviations of the plate's gap. `Unlike`: a gap far from the plate's. `Edge`: over 10% of the events at the line. A sample with fewer than 500 events shares the plate's gate and is not marked.
- `MostlyDyed` gives way to `DyedLookDead` or `KeepsSmall` when the sizes of the cells say more: live-gate-size.md. A mark never moves a gate. Where a mark holds for most of a cell line it is one note on the line instead (live-gate-dyed-lines.md).

## Checked
- Plates gated by hand (tests/private_autogate.rs, 384 samples): median F1 0.951, 0.965 and 0.881 with a gate per sample, against 0.953, 0.965 and 0.860 for the earlier split. Most of what is missing comes from the gates before it: inside the hand-drawn single cells a prototype of the rule reached 0.99.
- Unmixed private plates against gates made by a script with its own unmixing: where dead cells are bright, the share kept agrees within 1 point in the median well. Where most cells hold a moderate amount of dye the two disagree widely, and nearly all such wells are marked.

## What the dye cannot settle
- A large group with a moderate amount of dye may be dead, or live cells that took some up. The rule leaves it out and marks the gate. Cell size settles part of these (live-gate-size.md). Dead cells also lose the signal of surface stains, which FlowGo does not use.
- A control of killed cells on the plate would settle it, and is not asked for.

## Open
- The picture no longer shows the false dip either: app-unmixed-axis.md. The gate still does not depend on the plot's axis, except that its corners sit on the axis's grid, which is coarser around zero on a wider axis. On private unmixed plates the wider axis moved the share of live cells by more than 3 points only in wells of under 500 cells.
