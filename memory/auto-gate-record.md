# Why a gate is where it is: the rule kept with an automatic gate, and the source of a copied one

crates/flowgo-app/src/auto_record.rs. Command `math.gate`; "Why the gate is here" on a right-click in the gating tree; the assistant's tool explain_gate. `gates.tree` marks such populations with `auto`, and copies with `copied`.

- One object of kind "auto.gate" per gate, under the population's key, written in the same step by `AddAuto` (a chain of populations with a record each). It holds the rule and its settings (outline level and tightness, the limits for doublets, the live gate's ratio, the plate's usual gap and the cells off scale, or the point clicked), what the gate was fitted to, why it was marked, the corners it was given and FlowGo's version.
- A record is never changed. Whether the gate was moved since is found by comparing its corners with the stored gate, so no edit command has to know about records. When the gate is the same but its counts are not, the window says that a gate above it, the matrix or an axis changed.
- A range gate (a bead peak) has its two ends as the one pair of `corners`, and no `y`.
- A gate on the cells brighter than a control has no upper end: its one pair of `corners` holds the lower end twice (percent-positive.md).
- A removed gate leaves its record behind, so that an undo has it again. Population ids are never given out twice.
- The reason a gate was marked is kept as the sentence the person was shown, because it speaks of the plate as it was then.
- `gates.add` takes `auto`, the point given to `gates.auto.preview`. The interface sends it for an outline drawn with the Auto gate tool.

## Copied gates (gate_copies.rs, kind "gate.copy")
- Written in the same step for every gate that Apply gates to, a group, a sample joining a live group, a synchronized group or a template gives. `CopyTree::copy` and `SyncTree::sync` say which population came from which; the `Command`s of the same name in flowgo-analysis keep no record, so app code uses `CopyGatesTo` and `SyncGates`.
- It names the first gate, not the last step: a copy of an unchanged copy has the same source. Once a copy is moved, the next copy of it names that sample, and still the rule, as "changed before it was copied".
- It holds the key of the rule's record, not the record. Records are never deleted, so the key stays good when the first sample is removed.
- "Changed since" compares a digest of the gate's stored bytes. Another way of writing a rule's bytes (flowgo-gate `Rule::to_bytes`) would make every older copy look changed: keep the old writing for the digest then.
- A sync changes a gate under its own id, so the copy record is written again, and where a population has both records the copy's is the later one and is shown.
- A copied gate is not in `Session::auto_marks`: the mark was about the sample the rule ran on. The window repeats it as such.
- A template keeps the records its groups' gates need and drops the names of samples. The ids in those keys are never given out in the new workspace (`highest` in templates.rs).

## Not kept
- A boolean population has no record: it has no place of its own.
- Copies made by an earlier FlowGo have none.
- A FlowJo workspace has no place for it, so it is lost on the way through a .wsp file.
- Gates made by an earlier FlowGo have none.
