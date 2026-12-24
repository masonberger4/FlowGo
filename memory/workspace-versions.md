# Workspace versions, going back, and "Save a copy…"

Named versions (snapshots, restore points) live in the workspace file: `crates/flowgo-journal/src/versions.rs`, commands `versions.list`, `versions.save`, `versions.restore`, `versions.remove` and `workspace.copy` in `crates/flowgo-app/src/versions.rs`, the dialog in `app/src/ui/Versions.tsx`. What the person sees is in `app/README.md`, "Copies and versions".

- Why: undo ends at 1,000 steps or 256 MiB, and a workspace has no save step, so there was no way back to an earlier state that was sure to last.
- Going back is an ordinary journal step, so undo, redo and the engine's copy (`Open::follow`) need nothing of their own. In the same transaction the state until then is stored as an automatic version, "Before going back to NAME", unless a version already holds exactly that. So the work outlives the undo history too.
- Each distinct value of an object is stored once (`version_value`), and a version is a list of value numbers (`version_object`). Two versions are compared by those numbers, without reading values. Look a value up by its number: a lookup by version, kind and id made going back quadratic (9 s instead of 0.17 s for 10,000 objects).
- Saving or removing a version is no undo step and does not move the revision, so the "save for FlowJo" question on close is not affected. Going back does move it.
- The tables are made with the first version. The format number was not raised: a FlowGo without versions never reads the tables, so it should open and edit such a file and leave the versions alone (from the code; not tried with an old build).
- Ids given out since a version are not reused after going back.
- A copy is made with SQLite's `VACUUM INTO` a `.part` file, flushed, then renamed. It holds the undo history and the versions, and takes in what is still in the `-wal` file. It replaces nothing, and it is refused beside a leftover `-wal` file of its name, because SQLite would fold that file into the copy.
- Samples are kept by absolute path, so a copy in another folder still finds its FCS files. The files are not copied.
- Interface: a command that depends on the workspace on disk must wait for edits still on their way (`store.stored()`, `store.move()`), as undo does.
- Measured (cloud container, 10,001 objects of 300 bytes, `timing` example): save 26 ms, go back with every object changed 170 ms, copy 43 ms.

Not built: renaming a version, comparing two, automatic versions by time, tools for an assistant.
