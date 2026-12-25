---
name: flowgo-plate-results
description: Raw plate to unmixed, gated, checked results table.
---
# Raw plate to results

Use this when the person wants a plate worked from start to finish. FlowGo makes the measurement choices by fixed rules. You run the steps, report what FlowGo says, and ask where this page says to ask.

## Rules for the whole job

- Never place a gate by eye, change a matrix value or work out a number yourself. Every number you report comes from a tool's reply.
- When a tool answers "Held back", ask the person. Call it again with `confirmed: true` only after a yes.
- When a tool fails, read its message and fix the call once. If it fails again, stop and tell the person what it said.

## Before the first step

Call `workspace_state`. If the plate belongs in another workspace, call `open_workspace` with its path, or `create_workspace` with a new path and then `add_samples` with the folder of the FCS files. Ask the person for a path you do not know. If another workspace is open, FlowGo holds this back until the person says yes to closing it.

## Steps

1. Call `list_samples` with `limit: 5` and read the names, the plate and `total`. If the plate is not clear, look at more rows and ask the person which one. Pick it the same way in every later call: `plate: "<plate>"`, or `name_contains: "<text>"` when several plates carry the same plate name. Below, PICK stands for that argument.
   If the person gave a plate map (what each well holds), set it now as the skill `flowgo-plate-map` says. The table then has its columns, and each cell line gets a Live line of its own. Without one, ask whether the plate holds more than one cell line, and which wells hold which.
2. Call `propose_controls` with PICK. If the reply has `ask`, ask the person what each text means, and call it again with the answers in `stains`. Show the person the proposed controls and any kept control maps, and ask: "Are these the controls?" Wait for the answer. If FlowGo proposes none, ask which wells are unstained, which carry one stain only and which carry only the live/dead dye. If the plate has no controls, or its files hold values that are unmixed already, skip step 4.
3. Call `begin_job` with `label: "Unmix and gate <plate>"`.
4. Call `unmix_plate` with PICK and either `controls` as the person confirmed them, `map` with the name of a control map, or `from_plate_map: true` with the same `stains` when they came from the plate map. If it says that nothing was stored, call `end_job`, tell the person why and stop.
5. Call `auto_gate_samples` with PICK only. Leave out `like` and `steps`: FlowGo picks the parameters. If its `notes` say that no Live gate was placed, go on and put that in the report.
6. Call `results_table` with PICK and `name: "<plate> results"`. Keep the number it gives as `table`.
7. Call `end_job`. The whole job is now one step of undo.
8. Call `check_plate` with PICK.
9. Ask the person where to save the table, unless they said so. Call `export_table` with `id: <table>`, PICK and `path`, a full path ending in `.xlsx`. Add `math: true` if they want the formula behind every number.

## Report

In this order, in plain words:

1. What was done: how many samples were unmixed and gated, and where the table is.
2. What is doubtful: every matrix grade that is not `good` and its reasons, light no row explains, and the gates to look at. FlowGo groups them by reason: for each group say the gate, the reason and how many there are. Then name the wells in `open_first`, whose gates change the results most, with what `changes` says. Name the wells of `medians_resting_on_cells_off_scale` whose median has `≥`: it is only a lower limit.
3. That one Undo takes back the matrix, the gates and the table together. An exported file stays.

Do not call results final while `check_plate` lists something the person has not seen.
