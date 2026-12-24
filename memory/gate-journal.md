# Undoable gate edits (crates/flowgo-analysis; PR 11)

- `src/stored.rs` (kinds "population", "scale", "matrix", "sample.matrix", ids, byte encodings, NamedRule), `src/commands.rs`, `src/model.rs` (`Model::load`, `Model::apply`, `TreeDef::resolve`), `tests/journal.rs`. How to call the commands: the crate docs, section "Saving edits".
- Measured (release build, 1,000 samples with 20 populations and 30 scales each; measure again before reuse): CopyTree to 999 samples 0.33 s; Model::load 70 ms; resolve of 1,000 trees 16 ms; one gate nudge with Model::apply 0.14 ms.
- Choices: a version byte on every value; nudge on SetScale; a scales flag on CopyTree; a merge_key on Batch; resolve leaves out a population whose parameter has no scale; sibling order is creation order; removing a sample keeps its gates so undo restores them; siblings may share a name.
- Not built: FlowJo's drag of one gate onto a group with replace by name (CopyTree copies a whole tree); population names are not checked.

## A gate the sample cannot use (such as after a new matrix)
- Gates hold parameters by name. Giving a sample another matrix, or none, takes away `Comp-` results, so `TreeDef::resolve` leaves out the gates on them and everything inside those gates. The stored gates stay, and count again when the parameter is back.
- The engine crate only knows "population N is not in the tree". Every app command that takes a population must refuse it first with `Sampled::shown`, or `not_shown` when a mask is missing (crates/flowgo-app/src/analysis.rs). They name the population, the gate that is the cause, the parameter, the matrix that gives it and the sample's own.
- A table leaves only the columns of such a gate empty. Before, one broken gate emptied every statistic of the sample's row.
- Before a matrix is given, taken off or deleted: `lost_gates::lost` (crates/flowgo-app/src/lost_gates.rs) resolves each sample's tree with its parameters now and then, and lists the gates that would stop working, what depends on them, and how many samples. Gates that do not work now are not counted. With `hold: true`, comp.apply, assign, remove and unmix answer with that list in `held` and store nothing; the default is false, so an older caller is not stopped. A new command that changes a sample's matrix should take `hold` too.
- The screen always sends `hold` and asks ("Apply anyway"); after Build and apply, a yes sends the matrix already built to comp.apply. The assistant's tools send it unless `confirmed` is true and answer "Held back" (error code `held`, `Confirm::IfGatesLost`); there a yes builds the matrix again.
- Not noticed: a new matrix that gives a parameter of the same name but for another stain. The gate still counts, on other values.
- Not built, on purpose: moving a gate to the matching result of the new matrix. Its values differ, so the old edges could be wrong without anyone noticing.
