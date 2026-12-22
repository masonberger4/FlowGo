# Undoable gate edits (crates/flowgo-analysis; PR 11)

- `src/stored.rs` (kinds "population", "scale", "matrix", "sample.matrix", ids, byte encodings, NamedRule), `src/commands.rs`, `src/model.rs` (`Model::load`, `Model::apply`, `TreeDef::resolve`), `tests/journal.rs`. How to call the commands: the crate docs, section "Saving edits".
- Measured (release build, 1,000 samples with 20 populations and 30 scales each; measure again before reuse): CopyTree to 999 samples 0.33 s; Model::load 70 ms; resolve of 1,000 trees 16 ms; one gate nudge with Model::apply 0.14 ms.
- Choices: a version byte on every value; nudge on SetScale; a scales flag on CopyTree; a merge_key on Batch; resolve leaves out a population whose parameter has no scale; sibling order is creation order; removing a sample keeps its gates so undo restores them; siblings may share a name.
- Not built: FlowJo's drag of one gate onto a group with replace by name (CopyTree copies a whole tree); population names are not checked.
