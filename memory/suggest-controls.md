# Find a plate's controls in the cells when names say nothing: unstained wells, stain controls

- Engine: `flowgo_comp::suggest` (method in the module doc). App: `comp.propose` with `cells: true` (`controlmap.rs`, `propose_from_cells`); `beside` adds samples of other plates. Tool propose_controls: `look_at_cells`, `look_everywhere`. Screen: "What the cells show" under "Take controls from".
- It is for a person to confirm. `comp.unmix` never takes it by itself, and with an empty list "Build and apply" only fills the list.

## Idea
- Unstained wells cannot be told by brightness (kinds of cells differ 20-fold) or by the shape of their light alone. What works is the reverse question: from which set of wells does the rest of the plate show *few colours that many share*? Looked at from the true unstained wells, stained wells agree on one direction; from any other set they fall apart into many small groups.
- Sets tried: rows and columns (controls stand together) and, per detector, the wells with the least light there. The best 24 are tried again with every well added that showed nothing. This second look is needed: wells of one kind of cell in one column otherwise win.
- `powf(1.5)` in the score favours few large groups. A plain count let sets win from which the glow splits into several groups.

## When it says it is unsure
- No shared colour: all unstained, or all stained alike.
- Several stains in one sample: seen from how many directions a sample's light needs (four with over 2% each, or half of the plate with three). Refused, because mixtures pass for colours: on made-up panels the search gave confident wrong answers. The wells that need few directions are named; on the made-up panels these were the controls.
- Shared differences that are no clear colour in over 10% of the wells, or more than two colours with few plain wells: no unstained wells are proposed.
- Too few cells, samples (6) or detectors (6). A two-detector file cannot be done this way.

## What it cannot see
- A dye in every well. "Unstained" means without a colour that others have; the notes say so each time. With an unstained plate beside it the dye shows as a colour of its own.
- What a stain is called. Controls are named after the detector; the screen offers to rename all of one colour.
- A stain in only one or two wells is reported only when it makes up half of the light.

## Checked
- One private set of ten one-stain plates, with a live/dead dye on eight, against its well map. The limits were set on these same plates, so this shows that it can work, not how often it will. Alone: eight plates gave plain wells, all without the stain except for a well or two on two plates, and on one plate also wells whose stain never showed; one plate (all unstained) gave nothing; one gave stain controls and "unsure" for the unstained.
- With the unstained plates beside it, one plate's proposed wells (unstained, dye only, stain) were all right. The matrix from the proposal gave medians of the stain within 1% of the matrix from the known wells on the two plates compared (correlation 1.0000). The dye's own values differed by up to 21%.
- Made-up plates: `crates/flowgo-comp/tests/suggest.rs`.
- Not checked: a real multi-colour panel, beads, blood cells, other instruments.

## Traps
- On stained wells with little stain the dye is what shows, so they are proposed as the dye's controls. The note and "It also shows the light of" say it only when the stain can be seen.
- Some instruments give every plate one name. `lines_of` tells plates apart by folder and by what stands before the well in the file name.
- Time: about 4 to 8 s for a plate of 96 files with 44 detectors on 4 cores, 10 to 15 s for three plates. Of more than 200 samples only some are used for the search; all are looked at in the end.
