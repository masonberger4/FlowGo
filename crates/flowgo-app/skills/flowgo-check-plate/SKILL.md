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
   2. `matrices`: each `grade` that is not `good`, with its reasons. A `null` grade means FlowGo kept no quality figures, not that the matrix is bad. `light_no_row_explains` means a dye may lack a control.
   3. `without_matrix` and `without_gates`: were these samples meant to be left out? Ask if you do not know. Controls often are.
   4. `gates_to_look_at`: the wells and reasons.
   5. `few_events`: statistics from so few events are shaky.
4. For up to five of the marked gates, call `explain_gate` with the `sample` and `population` given, and say in one sentence what it found.

## How to say it

Give the count, the reason and the well for each kind of finding, the most serious first. Do not call a well bad: say what FlowGo saw. Leave the decision to exclude a well or to move a gate to the person.
