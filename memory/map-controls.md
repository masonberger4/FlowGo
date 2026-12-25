# Controls from the plate map: unstained, live/dead dye only, one known dye

- Engine: `crates/flowgo-app/src/map_controls.rs` (reads the texts, picks the wells), called by comp.propose (`by: "plate_map"`, or by itself when the map has a stain column). Dyes: `Dye::all_named` in `flowgo_comp::dyes`. Tools: propose_controls (`stains` for answers, `from_names`), unmix_plate (`from_plate_map`, `stains`, `leave_out`). Screen: "The plate map" under "Take controls from" (`FromPlateMap` in PlatePanel.tsx). Tests: unit tests in the file, `the_plate_map_names_the_controls_and_what_it_leaves_open_is_asked`, comp.spec.ts.

## How a text is read
- Only columns named after a stain, antibody or dye count, and not when the name also speaks of an amount (dose, lot, clone). Several such columns are read as one text. Without such a column the reply says which columns there are; none is guessed.
- One known dye: a control of that dye, whatever the antibody, also when the live/dead dye is named with it. Several dyes, FMO or "full stain": a sample. Live/dead words or dyes alone: the live/dead dye, named "Live/Dead" unless the map gives one name.
- Everything else is asked about: an antibody without its dye, "Isotype", "Blank", "None", "negative control", a tandem that is not in the list, "no", "not", "without", and a second part after "+" with no dye (unless the text speaks of a secondary antibody). Answers are not stored: the screen forgets them with the workspace, an assistant passes them again.

## Which wells
- All wells of a stain, up to a whole plate (96). A short list was tried and is worse: only 2 to 5 of about 55 wells of one stain were bright enough on some private plates, and which ones cannot be known from the map. Six live/dead wells were too few on one plate, 21 were enough.
- Unstained wells of other plates are added when the plate has fewer than 12 of its own. On a private plate with one unstained well and 21 cell lines, that well alone gave no row for the live/dead dye and so no Live gate; with 42 more from two other plates it gave both.
- A stain's wells on other plates are taken only when a well of the plate carries the dye and none holds it alone. If the live/dead dye is not named for the plate but other plates have dye-only wells, a note says so and nothing is added.
- Wells with other detectors than the plate are left out, with a note.

## Checked
- Four private A8 plates, with the set's own well table as the map: from one confirmation each got the main stain, the dye and a Live gate. On the plate whose reference is sound, medians per stain were 1.00 to 1.06 times the reference; on two plates the results equalled those from controls picked by script from the same table.

## Not built
- A column that says only whether a viability dye was added ("yes", "no"): it is not read, so such wells look as if they carried none.
- Dyes missing from the list (wrong-color.md): their wells are asked about.
- Known traps: a map that leaves the live/dead dye out of the stained wells' texts is common; dyed-controls.md is what makes such wells usable.
