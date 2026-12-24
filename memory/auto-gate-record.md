# Why an automatic gate is where it is: the rule kept with each gate

crates/flowgo-app/src/auto_record.rs. Command `math.gate`; "Why the gate is here" on a right-click in the gating tree; the assistant's tool explain_gate. `gates.tree` marks such populations with `auto`.

- One object of kind "auto.gate" per gate, under the population's key, written in the same step by `AddAuto` (a chain of populations with a record each). It holds the rule and its settings (outline level and tightness, the limits for doublets, the live gate's ratio and the plate's usual gap, or the point clicked), what the gate was fitted to, why it was marked, the corners it was given and FlowGo's version.
- A record is never changed. Whether the gate was moved since is found by comparing its corners with the stored gate, so no edit command has to know about records. When the gate is the same but its counts are not, the window says that a gate above it, the matrix or an axis changed.
- A range gate (a bead peak) has its two ends as the one pair of `corners`, and no `y`.
- A removed gate leaves its record behind, so that an undo has it again. Population ids are never given out twice.
- The reason a gate was marked is kept as the sentence the person was shown, because it speaks of the plate as it was then.
- `gates.add` takes `auto`, the point given to `gates.auto.preview`. The interface sends it for an outline drawn with the Auto gate tool.

## Not kept
- Gates copied to other samples (Apply gates to, synchronized groups, templates) have no record there: the rule placed them on another sample. A gate that a sync changes in place says it was changed.
- A FlowJo workspace has no place for it, so it is lost on the way through a .wsp file.
- Gates made by an earlier FlowGo have none.
