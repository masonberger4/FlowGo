# Workspace file, journal and undo (crates/flowgo-journal; PR 3)

- `WorkspaceFile` is one SQLite file in write-ahead mode, through rusqlite with the "bundled" feature (needs a C compiler to build).
- Contract: objects keyed by (kind, id) with opaque byte values. They change only through a Command (kind, label, optional merge_key and detail, `apply(&mut Edit)`) or `WorkspaceFile::edit` with a closure. Each touched object's before and after value is recorded in the same transaction, so undo and redo need no inverse. execute, undo and redo return a Step listing the changed (kind, id). `Edit::new_id` gives ids that are never reused.
- While open, `<name>-wal` and `<name>-shm` sit next to the workspace; a copy made while open or after a crash must include -wal. Write-ahead mode needs a local drive.
- Commands: `cargo test -p flowgo-journal`; `cargo run --release -p flowgo-journal --example timing -- <empty folder>`.
- Defaults: undo history capped at 1,000 steps and 256 MiB (newest step always kept); every edit flushed to the drive.
- Measured (cloud container; it may not really flush, so measure again on a real PC): one small edit 0.42 ms median, a 10,000-object command 73 ms, its undo 32 ms, reopening a 10,000-object file 1.3 ms.
- "Kill and reopen loses nothing" is tested in `tests/crash.rs`: a child process killed 12 times in a row while writing, and the write-ahead file cut at about 800 lengths, each compared with a model.
- Jobs: `WorkspaceFile::set_job` makes the commands that follow join one step under the job's label, through the merge key. The app sets it for each edit from a thread-local (`session::in_job`), so only the assistant's own tool calls join its job. An undo, a redo or a command outside the job ends the joining.
- Labels: the app's gate steps name the gate and the sample ("Change gate Cells on A01, name", `SampleRecord::place`). `analysis::execute` puts its label on a single command too; an empty label keeps the command's own.
