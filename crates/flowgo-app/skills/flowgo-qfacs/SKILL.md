---
name: flowgo-qfacs
description: qFACS: antigens per cell from PE bead plates.
---
# Run qFACS

Use this when the person wants antigens per cell, receptor numbers, ABC or Kd from a plate stained with PE antibodies and a tube of Quantibrite PE beads. FlowGo does the whole calculation. You make sure it has the right samples and gates, run it and report it.

## Rules

- Never work out a number yourself, and never change a value of the setup (bead lot, F/P, concentrations, layout) on your own. The person corrects their workbook, and you import it again.
- Never guess a gate, sample or parameter. When more than one fits, ask.
- When a tool answers "Held back", ask the person. Call it again with `confirmed: true` only after a yes.

## Steps

1. Call `check_qfacs`. If it says that there is no setup, ask for the filled-in setup workbook and call `import_qfacs_setup` with `path: "<workbook>"`. If the person has none, call `qfacs_blank_workbook` with a `path` for a new `.xlsx` file, tell them to fill it in, and stop.
2. Read the reply. Tell the person which bead sample and which plates it will use, and everything in `to_know`. If `ready` is true, go to step 4.
3. Go through `to_fix`. After each fix, read the new reply:
   - A plate has no samples, or the wrong ones: look at `plate_keywords_there_are` and ask which samples are which plate, unless the names make it plain. Then call `choose_qfacs_samples` with `plates: [{ "plate_id": "<ID>", "name_contains": "<text>" }]`, or `plate`, `group` or `samples` in place of `name_contains`.
   - Wells have no live gate: look at `populations_there_are`. If the gate is there under another name, ask, then call `choose_qfacs_samples` with `live_gate: "<path>"`. If the cells have no gates, follow the skill `flowgo-gate-plate` first.
   - The PE parameter is missing: show the person `parameters_there_are`, ask which one, and call `choose_qfacs_samples` with `pe_parameter: "<name>"`.
   - The bead gates are missing: look at `bead_samples_there_may_be`. If the four gates are there under other names, ask, then call `choose_qfacs_samples` with `beads: [{ "sample": <id>, "gates": ["<Low>", "<Med Low>", "<Med High>", "<High>"] }]`. If there are none, call `gate_bead_peaks`. It needs no arguments when one sample can be the beads and the setup has one bead run. Otherwise ask which sample is the beads, then call it with `sample: <id>`, and `bead_run: "<ID>"` when the setup has more than one. Tell the person how many events each gate has and everything in `to_check`. If it answers that it is not sure of the four peaks, it has placed nothing: tell the person what it found, ask them to draw four gates on the PE peaks in FlowGo, named Low, Med Low, Med High and High, and stop. Never draw these gates yourself.
   - Anything about the setup itself, such as a bead value or a layout row: tell the person what it says. They correct the workbook, and you import it again.
   Then call `check_qfacs` once more. Stop if it is still not `ready`.
4. Call `run_qfacs`. If `calculated` is false, tell the person the `errors` and `problems`, and stop.
5. If `next_offset` in `fits` is not null, call `qfacs_results` with `show: "fits"` and `offset: <next_offset>` until it is null.
6. Ask where to save the results workbook, unless the person said so. Call `export_qfacs` with `path`, a full path ending in `.xlsx`. If `same_numbers_as_last_run` is false, read the fits again before you report.

## Report

In this order:

1. The beads: for each bead run, its `check` and `r2`. If `check` is not `PASS`, say so first, because every number rests on that line.
2. For each cell line and antibody, `antigens_per_cell` and `kd_nM`, with the flags. There can be two rows, one per `model`: `Isotype` takes the isotype control away, `NS` fits the non-specific part. Give both and do not pick one or average them. When a flag says that they disagree, say it.
3. `ND` means that no specific binding was found. It is not zero. `not fitted` means that there is no number.
4. The flagged wells: the count of each kind and the first few.
5. Where the workbook is.

## When the person asks

- How a number came about: call `show_qfacs_math`, for a fit with `of: "fit"`, `number: "antigens"`, `cell_line`, `reagent` and `model`. For a well use `of: "well"`, `number: "abc"`, `plate` and `well`.
- About wells: call `qfacs_results` with `show: "wells"`, and `flagged: true` for the flagged ones only.
