# A dim stain every cell carries: live/dead (viability) dye in the unmixing matrix

- Engine: `flowgo_comp::carried` (method in the module doc) and `Pooled::add_carried` in `quality.rs`. `comp.run`, and so `comp.unmix` and unmix_plate, calls it by itself for a spectral matrix with autofluorescence on.
- What triggers it: controls given as `stain` with a stain name, where the ordinary way (brighter than the unstained control in one detector) gives that stain no row or a poor one. The person gives the dye-only wells under one name; nothing else to set.
- Method: take the autofluorescence signatures out of every event, find the direction in which dye-only events have the most light more than unstained ones, keep the wells whose directions agree (cosine 0.97), pool them.

## Why it is safe to use
- With the autofluorescence rows in the matrix, least squares gives every other stain the same result whatever part of the dye's signature those rows can make up. So only the part beyond the glow has to be right, and that part is what is measured. The rest of the row's shape is an estimate for show; the more autofluorescence rows, the less of it is known.
- Never use such a row in a matrix without the same autofluorescence rows.
- Agreement is the guard, not brightness. On a private plate set, held-out unstained wells often showed "a stain" of their own (the glow differs from day to day), with a stain index as high as the dye's, but no majority of them agreed. Hence: at least two controls and more than half of those that show something, else no row.

## Choices (FlowGo's own; FlowJo publishes nothing like it)
- Weak at best: a dye is told from the glow by color alone. One control alone gives poor, and never replaces a poor row found the ordinary way.
- A stain whose light has the color of another row, or lies outside the detector the person named, gets no row, and the notes say why. Two dim stains of one color are both left out.

## Checked
- Private plates with an independent matrix as reference: signatures from half of the dye-only wells, tested on the other half. The main stain's spread on dye-only wells came down to what the reference's dye row gives, on every plate whose main stain had a good control. Unstained wells were not widened.
- Made-up plates: `crates/flowgo-app/tests/unmix_plate.rs`, one with a dim dye and one with unstained wells called a dye.

## Traps
- Stained wells usually carry the dye as well. When no stained well is bright, the pooled "stain" can take the dye's color: the row then peaks in the dye's detector and the notes say the two look alike. Not solved; brighter controls are the way out.
- Wells with an isotype control and the dye, given as that stain, can be found "by color" as the stain while the light is the dye's. Giving the dye-only wells too makes FlowGo notice (same color).

## Not built
- A dead-cell control (heat-killed cells) as a bright dye control needs nothing new: it is an ordinary stain.
- Taking the dye's light out of the stained controls before their signature is made.
