# Live gate where only one cell line shows a gap between live and dead cells

Engine: `few_gaps` and `beside_gap_of_few` in crates/flowgo-gate/src/auto.rs, `between_all`, `between_each`, `is_live_side` in src/viability.rs, `FewSamples` in `LiveLine::few`. App: `FewOf` in crates/flowgo-app/src/live_lines.rs, kept in the gate's record. Tests: `smeared` in both crates.

- Why: on a raw (not unmixed) plate with many cell lines, most dyed, the groups run into each other. If fewer than one sample in ten shows a gap, the plate has none, and every dyed line used to be kept as live, with a note that no sample shows live and dead cells apart. One line did.
- Only when the plate shows no gap at all, neither in one sample of ten nor pooled. Then each cell line's samples (3 at least) are pooled, on an axis of their own: a gap that comes and goes between wells, or with half the events, is steady in the pool. Without a plate map it takes 3 samples that each show one, which is less steady: with half the events it was not found.
- A line lends its gap only when at least 20% of its cells lie above (`DYED_LEAST`) and 10% below (`LIVE_LEAST`). A few brighter cells above a dyed group make a gap too, and so do a few dim ones below a live group; the second threw out a healthy line in a trial. Of two such lines the lower gap is taken, because dyed cells count as dead.
- A group within 2 deviations of that gap may be on either side. Its shape decides: live cells trail off upwards, towards their few dyed ones, dyed cells downwards (`leans_up`). It is live when its peak is at or below the gap and it leans up, else the gap is the line. That is decided once for a cell line from all its wells. Well by well, some wells of a healthy line lost over half of their cells. These wells are marked `Between`.
- One note says whose gap it is, and the record names it.

## Is one line's gap safe for the others?
Measured in December 2026 on eight private plates, raw, 9 to 21 cell lines each: every line that shows a gap lent it to every other, against the share of live cells after unmixing.
- Plates with mostly live cells: 1 point off in the median, no well over 20, whichever line lends. The groups lie far below any gap.
- Plates with mostly dyed cells: 4 to 9 points off in the median, 7 to 26% of wells over 20. Without a gap it was about 75 points.
- The gap a line needs differs by up to 2.4 times within a plate. The lines that need the highest lose up to 40 points of live cells.

## Checked
- The two plates this was made for: from about 75 to 7 and 8 points off the unmixed share in the median well, and the same on random halves and quarters of the events. The healthy line stays within about 10 points. 13 other raw plates and eight unmixed ones: no well changes.
- The limits were set on these same plates.

## Open
- Half of a plate without the line that shows the gap is as before: all kept as live, with the note that nothing can tell.
- A sample close to the plate's own gap (one sample in ten shows one) still goes by its peak alone, so wells of one line can turn out nearly all live or nearly all dead. They are marked `Between`.
