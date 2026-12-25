# Live gate where nearly all cells of a line took up the dye, or all cells lie in one group

Engine: `judge` and `note_on` in crates/flowgo-app/src/live_lines.rs, `live_gap_elsewhere` in src/live_elsewhere.rs, `Check::OneGroup` and `AutoStep::gap` in flowgo-gate. Command `gates.live.notes`. Screen: "Live gate: N notes" above the sample list. Assistant: `live_lines.notes` of auto_gate_samples, `live_gates_of_whole_cell_lines` of check_plate. Tests: crates/flowgo-app/tests/live_lines.rs.

Dyed cells count as dead (the owner's rule).

## One note a line
- When the live gate keeps under half of the cells in more than half of a line's samples (3 at least with 500 cells), the line gets one note, and its samples lose the marks `MostlyDyed`, `DyedLookDead`, `KeepsSmall` and `Between`. The note counts the last two. `Edge` and `Unlike` stay: they are about where the line lies in that well.
- Without a plate map all samples count as one line, but nine in ten must be so: otherwise the marks are what tells the wells apart.
- A sample of such a line with under 50 live cells keeps a mark (`FEW_LIVE`). It is lower than the 100 of `FEW_EVENTS`, below which check_plate lists every population: at 100 whole lines would be marked again.
- The sentence is kept in the record of each gate (`line_note`), so it is there after opening again and goes with an undo.

## All cells in one group
- One cell line with a gap of its own places the line of the others first (live-gate-few-samples.md). What follows is for when there is none.
- With no gap in any sample, the one group used to be taken for live cells without a word, also when all of it was dyed. Raw, the two look alike: undyed groups lie 2.2 to 2.3 widths of their own from zero, a dyed one 2.0.
- Unmixed cells without dye lie around zero (within about one width). There nothing is asked.
- Else other samples of the workspace place the line, read with the matrix of the gated ones, and only when the cytometer and the voltages of the dye's and scatter's detectors are the same: up to 32, those of the same plate first, when 3 of them show a gap. Failing that, up to 8 that the plate map or file name calls unstained: the line goes at 1.5 times where their cells end (`ABOVE_UNSTAINED`), because the glow of cell lines differs by up to about 2.3 times.
- When there are none, the group is kept as live and the line's note says that nothing can tell, and whether no sample shows a gap or too few do. A healthy raw plate without dead cells gets this note too.
- The gate then has to lie below every cell. It is the empty part of the plot between zero and the line; before, such a sample could not be gated at all.

## Checked (private plates, December 2026)
- 14 plates, 1,246 wells: no well keeps another number of live cells than before. Marks fall from 745 to 244 and lines nearly or mostly dyed have one note each.
- A half plate in one dyed group, gated alone: 99.7% kept with a note when the workspace holds nothing else, 1.2% with the other half beside it, 1.0% with other plates.
- One dyed line of an unmixed plate against three unstained wells of another plate: 4% kept, under 1% with its own plate.
- The limits were set on these same plates.

## Not built
- A few brighter cells in every sample of a line gated alone make a gap above a dyed group, and it is then kept as live. Not seen on the 14 plates.
- Copied gates carry no note.
