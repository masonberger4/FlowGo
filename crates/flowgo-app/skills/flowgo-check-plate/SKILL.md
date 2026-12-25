---
name: flowgo-check-plate
description: List the wells and gates of a plate worth a look.
---
# Check a plate

Use this after unmixing and gating, before results are reported, or when the person asks whether a plate is good. It changes nothing.

## Steps

1. Call `check_plate` with `plate: "<plate>"`, or `name_contains: "<text>"` when several plates carry the same plate name.
2. If `nothing_to_look_at` is true, say so in one sentence and stop.
3. Otherwise go through the reply in this order and tell the person what applies:
   1. `problems`: files that moved, or gates that cannot be worked out. These samples have no results.
   2. `matrices`: each `grade` that is not `good`, with its reasons. A `null` grade means FlowGo kept no quality figures, not that the matrix is bad. `light_no_row_explains` means a dye may lack a control. `detectors_below_zero` lists samples whose files hold values below zero, where the stains in `stains_too_low` come out too low in dim cells.
   3. `without_matrix` and `without_gates`: were these samples meant to be left out? Ask if you do not know. Controls often are.
   4. `gates_to_look_at`: `open_first` holds the marked gates that change the results most, in order. `changes` gives the median that moves most, with the gate and with it left out. Where the two are alike, the gate hardly matters. `groups` holds all marked gates by gate and reason: for each group say the gate, the `reason` and the `count`. Do not read out every well: `all` lists them, for when the person asks which.
   5. `few_events`: statistics from so few events are shaky.
   6. `medians_resting_on_cells_off_scale`: many cells there are too bright for the instrument. Give the `count`, and name the wells whose median has `≥`: their true median is that or higher.
4. For the first five gates in `open_first`, call `explain_gate` with its `sample` and `population`, and say in one sentence what it found and what `changes` says. Tell the person that "worth a look" above the sample list shows the marked samples in the same order.

## How to say it

Give the count, the reason and a few wells for each kind of finding, the most serious first. Do not call a well bad: say what FlowGo saw. Leave the decision to exclude a well or to move a gate to the person.
