# Stain controls that also carry a live/dead (viability) dye: agreement beyond the glow, two stains of one colour

- Engine: `flowgo_comp::quality::pool_beyond_glow` (method in its doc). `comp.run` calls it for a spectral matrix with autofluorescence on; without those rows `pool` compares raw signatures as before.
- The case: every stained well also carries the dye, and only a few are bright. The dim ones exceed the unstained control only where the dye shines (dead cells take up much of it), so they give "the stain" the dye's signature, agree with each other, and used to outvote the bright wells. The stain's row then peaked in the dye's detector.

## Why controls are compared beyond the glow
- Least squares gives a stain the same result whatever its row holds of other rows of the matrix: only the part outside their span matters. Wells with other cells or more dye differ exactly in those parts. So with autofluorescence rows, two controls agree when their signatures agree once the glow and every dye found by colour are taken out (`Sight`, `Glow::beyond`).
- Only the glow and by-colour dyes are taken out, never an ordinary stain: a control that holds some of another real stain would shift that stain's values, and must keep disagreeing.
- The pooled row itself is still the mean of raw medians. It holds some dye and glow (a dyed well's stained events less an undyed unstained control). The stain's result does not depend on that; the dye's own value in very bright cells does, enough to keep dead ones as live. The dye's light is taken out again afterwards: bright-cells-dye.md.

## Two stains of one colour (choices, FlowGo's own)
- The stain whose controls show a second colour gives the shared one up: its controls of the shared colour are set aside (`Reason::ShowsOnly`, counted in the stain's note and in `shows_only` of the quality row) and its row is made from the rest. "A second colour" is a weak or better row once those controls are set aside.
- Both have a second colour: the stain with the larger share of its controls in the shared colour keeps it. Neither has: as before (both rows and a look-alike note, or both left out when both are dim).
- The same holds against a dye found by colour, and every other stain's control that shows only that dye is set aside.

## Checked
- Private plate set, eight plates, dye signature from half of the dye-only wells and tested on the other half, reference the main stain's row from a plate with dozens of bright wells. On the five plates with 2 to 5 bright wells among 55 to 59: before, the row peaked in the dye's detector, per-well medians were 2 to 24 times the reference's (once of the wrong sign) and the spread on held-out dye-only wells 5 to 80 times; after, cosine with the reference 0.98 to 1.00 raw and 1.000 beyond the other rows, medians within 2%, the same spread. The three plates that were good did not change.
- Made-up plates: two tests in `crates/flowgo-app/tests/unmix_plate.rs` (the dye with a row of its own, and found by colour). Both fail on the code before this change.

## Traps and not built
- "Shows only the dye" needs cosine 0.97 with the dye's colour. On some plates the dim wells fall short and are only left out as "another shape"; the row was still right because the bright wells agree once the glow is out. On one plate the dim wells were the larger group and won: the stain had no sound row in the first pass, was then found by colour, and got a row of mostly glow. Its values were 1.6 times the reference's and 1.6 times as wide, with a "weak" grade as the only sign. Poor controls therefore no longer outvote two better ones that agree. Checked on eight private plates, twice each with other dye wells: that plate came within 1% of the reference, and the other seven matrices stayed the same to the last digit.
- A stain with no bright well at all is not helped: a control from another plate is the way out. When the stain is a known dye it is refused for its colour (wrong-color.md).
- Not built: dye-only wells as the unstained events for stained wells that carry the dye, which would keep the dye out of the row itself.
