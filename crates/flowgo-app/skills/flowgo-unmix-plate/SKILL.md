---
name: flowgo-unmix-plate
description: Unmix or compensate a plate from its control wells.
---
# Unmix a plate

Use this when samples need unmixing or compensation. FlowGo grades the controls, builds the matrix and gives it to the samples in one undo step.

## Steps

1. Pick the plate: `plate: "<plate>"`, or `name_contains: "<text>"` when several plates carry the same plate name. Below, PICK stands for that argument. `list_samples` shows names and plates.
2. Call `propose_controls` with PICK. It changes nothing. If the person named a control map, add `map: "<name>"`.
   If `source` in the reply is `plate_map`, the plate map names the controls. First ask the person what each text in `ask` means, and call it again with their answers: `stains: {"<text>": "<meaning>"}`, where the meaning is `unstained`, `Live/Dead`, the name of the one stain, or `not a control`. Then show each group: the stain, how many wells, what the map says of them and how many are on other plates.
3. Show the person the proposed controls and what each is for. Ask them to confirm or correct the list. The list may be empty when there is no plate map, no control map and nothing in the file names. If the person can say what each well holds, set a plate map as the skill `flowgo-plate-map` says and go back to step 2. If not, ask which wells are controls. If they do not know, call `propose_controls` again with `look_at_cells: true`, and with `look_everywhere: true` when the controls may be on another plate. That is a guess from the cells: show it, read out its `notes`, and use it only after a yes. The person knows which wells are:
   - unstained: `use: "unstained"`
   - stained with one stain: `use: "stain"` and `stain: "<name>"`. Several wells may carry the same stain. Give them the same name.
   - stained with the live/dead dye only: also `use: "stain"`, all with one name such as "Live/Dead". Without these wells the dye's light ends up in the other stains.
4. Call `unmix_plate` with PICK, and `controls` as confirmed, or `map`, or `from_plate_map: true` with the same `stains` and with `leave_out: [<sample ids>]` for wells the person rejects. Add `save_map: "<name>"` if the next plate has the same layout, so that it needs only the map's name. If it answers "Held back", gates of these samples are on parameters the new matrix does not give: tell the person which gates, and call it again with `confirmed: true` only after a yes.
5. Read `notes` and the grades in the reply.

## What the reply means

- `good`: use it.
- `weak`: use it, and tell the person the reason.
- `poor`: tell the person that results in this stain should not be trusted, and what control would fix it: a brighter one, or more cells.
- `refused_for_wrong_color`: this stain got no result, because its controls are brightest in `detector` while its dye shines in `expected`. Tell the person first. The controls are probably too dim. `brighter` lists samples that show the dye well: name them, and ask which of them carry that stain and no other. Unmix again with those.
- `unexplained_light`: many samples carry light that no control accounts for, such as a dye without a control. Tell the person first, because every stain is off in those samples. Ask whether there is a dye that was not named.
- `detectors_below_zero`: in these samples part of the cells (`share`) read below zero in the files themselves, so the stains in `stains_too_low` come out too low in those cells. Name the samples. Another control or a new unmixing does not fix it.
- `left_out`: samples that did not get the matrix, because they lack its detectors.

## Do not

- Do not use a well with several stains as the control of one stain.
- Do not guess what a well holds. Ask.
- Do not run it a second time to get a better grade without telling the person what you changed.

One Undo takes the matrix back. Next: `flowgo-gate-plate`.
