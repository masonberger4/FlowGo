# Live gate per cell line: kinds of cells that take up different amounts of a viability dye

Engine: `auto_gate_kinds` in crates/flowgo-gate/src/auto.rs, `Common::of_kind` in src/viability.rs. App: crates/flowgo-app/src/live_lines.rs, `cell_lines` of `gates.auto.plate`, command `gates.auto.lines`. Screen: "Live line" in the Auto gate box (app/src/plot/AutoPlate.tsx). Assistant: `cell_line_column` and `live_lines` of auto_gate_samples. Tests: crates/flowgo-app/tests/live_lines.rs, app/e2e/auto.spec.ts.

- Why: the live cells of one line can hold more dye than the dead ones of another. With one gap for the plate, wells without a clear gap of their own borrow a line that is wrong for all of their cells.
- Which cells a well holds comes from the plate map (app-plate-map.md). A column called Cell line or the like is found by its name (`NAMES`); any other has to be chosen. Without a map there is one line for all, and the box and the assistant ask for one. The gates do not follow a later change of the map.
- Only the live gate uses it. Cells and single cells are fitted as before (auto-gating.md).

## When a cell line gets a line of its own
At least 3 of its samples, and one in ten, show a gap. The usual gap is their median, on an axis as wide as this line's own live cells: on the plate's axis, a line that takes up little dye shows no gap at all. Everything else follows the gap of the whole plate as before, marks included. So does a line whose gap
- would keep over 20 points more of its cells than the plate's gap does (`TURNS`). With nearly all cells in one dyed group, a few brighter ones make a gap above it, and the whole line would turn from dead to live. Fitting each line apart without this did so to whole lines on five of eight private plates, and took their marks away;
- lies within half a width of zero (`KIND_LEAST`), among cells without dye;
- has under 3% of the line's cells below it: there is no live group to part.

The dye alone cannot say whether one dyed group is alive. The reply lists such lines with `own: false` and a low `kept_percent`; asking the person once for each is not built.

A well with one group near its own line's gap takes that gap as it is, and is marked `Between`. Between unlike cells the group's width moves the line instead (`cut_of`), which emptied such wells.

## Checked
- Private plates gated by hand, two kinds of cells each (December 2026): in the half that one line got most wrong, all 48 wells are within 10 points of the hand-drawn live share, against none before. No half got worse. Two halves in one dyed group are as wrong as before, and marked.
- Eight private unmixed plates with 9 to 21 cell lines: 4 of 669 wells move by over 10 points, all of one line in one dyed group, and all to fewer live cells.
- The limits were set on these same plates.

## Not built
- The reading of the dye in cells off the instrument's scale is learned with one line for all (off-scale-cells.md); the gate on it uses the cell lines.
