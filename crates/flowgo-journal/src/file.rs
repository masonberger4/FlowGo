//! The workspace file: objects, the journal of commands, undo and redo.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::edit::{At, Command, Edit, Effect, list_ids, object_exists, read_object, write_object};
use crate::error::{CommandError, JournalError};

/// Marks a database file as a FlowGo workspace: the letters "FLGW".
const APPLICATION_ID: i64 = 0x464C_4757;
/// The layout of the tables below. Raised when the layout changes.
const FORMAT_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE head (
    one INTEGER PRIMARY KEY CHECK (one = 1),
    cursor INTEGER NOT NULL,
    last_seq INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    session INTEGER NOT NULL,
    last_id INTEGER NOT NULL
);
INSERT INTO head VALUES (1, 0, 0, 0, 0, 0);
CREATE TABLE object (
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    value BLOB NOT NULL,
    PRIMARY KEY (kind, id)
);
CREATE TABLE journal (
    seq INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    label TEXT NOT NULL,
    detail BLOB,
    at_ms INTEGER NOT NULL,
    session INTEGER NOT NULL,
    bytes INTEGER NOT NULL
);
CREATE TABLE journal_change (
    seq INTEGER NOT NULL,
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    before BLOB,
    after BLOB,
    PRIMARY KEY (seq, kind, id)
);
";

/// How hard each edit is pushed to disk before the call returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Durability {
    /// Every edit is flushed to the drive. An edit that returned is still
    /// there after a power cut. This is the default.
    #[default]
    PowerCut,
    /// Every edit is handed to the operating system. An edit that returned is
    /// still there after FlowGo is killed or crashes, and the last few may be
    /// lost in a power cut. The file stays consistent either way. Faster.
    ProcessKill,
}

/// Settings for opening a workspace file.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Options {
    /// The most steps of undo the file keeps. Older steps are dropped as new
    /// ones arrive. `None` keeps every step.
    pub history_limit: Option<u64>,
    /// The most bytes of undo the file keeps, counted as the before and
    /// after values of every step. Older steps are dropped as new ones
    /// arrive, and the newest step is always kept. `None` sets no cap.
    pub history_bytes: Option<u64>,
    /// How hard each edit is pushed to disk.
    pub durability: Durability,
}

impl Default for Options {
    /// 1,000 steps of undo in at most 256 MiB, safe against a power cut.
    fn default() -> Options {
        Options {
            history_limit: Some(1_000),
            history_bytes: Some(256 * 1024 * 1024),
            durability: Durability::PowerCut,
        }
    }
}

/// One object that a step changed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Changed {
    /// The kind of the object.
    pub kind: String,
    /// The id of the object.
    pub id: String,
    /// What happened to it.
    pub effect: Effect,
}

/// What a command, an undo or a redo just did. `changes` lists every object
/// that now holds something else, so the caller can load those again and
/// recompute what depends on them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The journal entry's number. Numbers only go up and are never reused.
    pub seq: u64,
    /// The command's kind, such as `gate.create`.
    pub kind: String,
    /// The command's label, such as `Create gate Lymphocytes`.
    pub label: String,
    /// The objects that changed, ordered by kind and id.
    pub changes: Vec<Changed>,
}

/// One entry of the journal, as listed by [`WorkspaceFile::history`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The entry's number.
    pub seq: u64,
    /// The command's kind.
    pub kind: String,
    /// The command's label.
    pub label: String,
    /// The command's own record of its arguments, if it kept one.
    pub detail: Option<Vec<u8>>,
    /// When the command ran, in milliseconds since 1970-01-01 UTC.
    pub at_unix_ms: i64,
    /// Which opening of the file the command ran in. The first is 1.
    pub session: u64,
    /// Whether the entry is currently undone, which means redo can bring it
    /// back.
    pub undone: bool,
}

/// The row that says where the journal stands.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Head {
    /// Entries up to this number are applied. Later ones are undone.
    cursor: i64,
    /// The highest entry number given out.
    last_seq: i64,
    /// Goes up by one with every change to the objects.
    pub(crate) revision: i64,
    /// Goes up by one each time the file is opened.
    session: i64,
    /// The highest id given out by [`Edit::new_id`].
    last_id: i64,
}

/// What a command says about itself.
struct Meta<'a> {
    kind: &'a str,
    label: String,
    merge_key: Option<String>,
    detail: Option<Vec<u8>>,
}

/// A FlowGo workspace file.
///
/// The file is a store of objects, each named by a kind and an id and holding
/// bytes that only the owner of that kind reads. Objects change only through
/// commands. Every command is written to the file's journal in the same
/// transaction as its changes, so there is nothing to save and nothing to
/// lose: after a crash the file holds every command that returned, whole.
///
/// # Example
///
/// ```
/// use flowgo_journal::WorkspaceFile;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # let folder = std::env::temp_dir().join(format!("flowgo-journal-doc-{}", std::process::id()));
/// # std::fs::create_dir_all(&folder)?;
/// # let path = folder.join("experiment.flowgo");
/// # let _ = std::fs::remove_file(&path);
/// let mut workspace = WorkspaceFile::open(&path)?;
///
/// workspace.edit("gate.create", "Create gate Lymphocytes", |edit| {
///     edit.put("gate", "1", b"polygon ...")?;
///     Ok(())
/// })?;
/// assert_eq!(workspace.get("gate", "1")?.as_deref(), Some(&b"polygon ..."[..]));
///
/// workspace.undo()?;
/// assert_eq!(workspace.get("gate", "1")?, None);
///
/// workspace.redo()?;
/// assert!(workspace.contains("gate", "1")?);
/// # drop(workspace);
/// # std::fs::remove_dir_all(&folder)?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct WorkspaceFile {
    pub(crate) conn: Connection,
    pub(crate) path: PathBuf,
    options: Options,
    session: i64,
    pub(crate) revision: i64,
    /// The entry the next command may merge into, with its merge key. Set by
    /// a command that has a key, cleared by anything else.
    merge: Option<(i64, String)>,
    /// The job the next commands belong to: see [`WorkspaceFile::set_job`].
    job: Option<Job>,
}

/// Several commands that undo takes back together, under one label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// What tells this job from every other one of the file.
    pub key: String,
    /// The label of the job's step in the history.
    pub label: String,
}

impl WorkspaceFile {
    /// Opens a workspace file with the default [`Options`], creating it when
    /// it does not exist.
    ///
    /// # Errors
    ///
    /// When the file is not a FlowGo workspace, was written by a newer
    /// FlowGo, or cannot be opened for writing.
    pub fn open(path: impl AsRef<Path>) -> Result<WorkspaceFile, JournalError> {
        WorkspaceFile::open_with(path, Options::default())
    }

    /// Opens a workspace file, creating it when it does not exist.
    ///
    /// # Errors
    ///
    /// When the file is not a FlowGo workspace, was written by a newer
    /// FlowGo, or cannot be opened for writing.
    pub fn open_with(path: impl AsRef<Path>, options: Options) -> Result<WorkspaceFile, JournalError> {
        let path = path.as_ref().to_path_buf();
        // No URI flag: the path is a plain file name, whatever it starts with.
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(&path, flags).at(&path)?;
        conn.busy_timeout(Duration::from_secs(5)).at(&path)?;
        conn.set_prepared_statement_cache_capacity(32);
        // A workspace needs no triggers or views, so none found in a file
        // gets to run functions with side effects.
        conn.pragma_update(None, "trusted_schema", false).at(&path)?;

        // Look before changing anything, so a file that is not a workspace
        // is left exactly as it was.
        let is_new = inspect(&conn, &path)?;

        // Write-ahead mode: a change is appended to a side file and is whole
        // or absent after a crash. Where the drive cannot do it, the engine
        // stays in rollback mode, which is as safe when every commit is
        // flushed.
        let mode: String = conn
            .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
            .at(&path)?;
        let wal = mode.eq_ignore_ascii_case("wal");
        let synchronous = match options.durability {
            Durability::ProcessKill if wal => "NORMAL",
            _ => "FULL",
        };
        conn.pragma_update(None, "synchronous", synchronous).at(&path)?;
        // Give a side file that one large command grew back to the drive.
        conn.pragma_update(None, "journal_size_limit", 16 * 1024 * 1024)
            .at(&path)?;

        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .at(&path)?;
        // Checked again under the write lock, in case two programs create
        // the same file at once.
        if is_new && inspect(&tx, &path)? {
            tx.execute_batch(SCHEMA).at(&path)?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)
                .at(&path)?;
            tx.pragma_update(None, "user_version", FORMAT_VERSION).at(&path)?;
        }
        tx.execute("UPDATE head SET session = session + 1", [])
            .at(&path)?;
        let head = read_head(&tx, &path)?;
        tx.commit().at(&path)?;

        Ok(WorkspaceFile {
            conn,
            path,
            options,
            session: head.session,
            revision: head.revision,
            merge: None,
            job: None,
        })
    }

    /// The file's path, as given to `open`.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// How many times the file has been opened, counting this one.
    #[must_use]
    pub fn session(&self) -> u64 {
        to_u64(self.session)
    }

    /// The revision of the objects as this handle last saw them. It goes up
    /// by one with every command, undo and redo that changes something.
    #[must_use]
    pub fn revision(&self) -> u64 {
        to_u64(self.revision)
    }

    /// Makes the commands that follow parts of `job`, until it is set to
    /// `None`: each joins the step of the command before it when that one
    /// was part of the same job and is still the newest step, and the step
    /// carries the job's label. So one undo takes back all of a job that
    /// nothing else interrupted. An undo, a redo or a command outside the
    /// job ends the joining, and the job's later commands start a new step.
    pub fn set_job(&mut self, job: Option<Job>) {
        self.job = job;
    }

    /// Catches up with changes made through another handle and returns the
    /// file's revision. Anything the caller keeps in memory about the
    /// objects is out of date when the revision moved.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn refresh(&mut self) -> Result<u64, JournalError> {
        let head = read_head(&self.conn, &self.path)?;
        self.revision = head.revision;
        self.merge = None;
        Ok(to_u64(head.revision))
    }

    /// The value of an object, or `None` when there is no such object.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn get(&self, kind: &str, id: &str) -> Result<Option<Vec<u8>>, JournalError> {
        read_object(&self.conn, &self.path, kind, id)
    }

    /// Whether an object exists.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn contains(&self, kind: &str, id: &str) -> Result<bool, JournalError> {
        object_exists(&self.conn, &self.path, kind, id)
    }

    /// The ids of every object of a kind, in order.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn ids(&self, kind: &str) -> Result<Vec<String>, JournalError> {
        list_ids(&self.conn, &self.path, kind)
    }

    /// How many objects of a kind there are.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn count(&self, kind: &str) -> Result<u64, JournalError> {
        let count: i64 = self
            .conn
            .prepare_cached("SELECT count(*) FROM object WHERE kind = ?1")
            .at(&self.path)?
            .query_row(params![kind], |row| row.get(0))
            .at(&self.path)?;
        Ok(to_u64(count))
    }

    /// Calls `visit` with the id and value of every object of a kind, in
    /// order of id, one at a time. This is how a kind's owner loads its
    /// objects when the workspace opens.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn for_each(&self, kind: &str, mut visit: impl FnMut(&str, &[u8])) -> Result<(), JournalError> {
        let path = self.path.as_path();
        let mut statement = self
            .conn
            .prepare_cached("SELECT id, value FROM object WHERE kind = ?1 ORDER BY id")
            .at(path)?;
        let mut rows = statement.query(params![kind]).at(path)?;
        while let Some(row) = rows.next().at(path)? {
            let id: String = row.get(0).at(path)?;
            let value: Vec<u8> = row.get(1).at(path)?;
            visit(&id, &value);
        }
        Ok(())
    }

    /// Runs a command and writes it to the journal with its changes, as one
    /// step of undo. Returns `None` when the command changed nothing, in
    /// which case the journal is left as it was.
    ///
    /// Any steps that were undone and not redone are dropped, as in any
    /// editor: a new edit ends the chance to redo.
    ///
    /// # Errors
    ///
    /// [`JournalError::Command`] when the command fails, and the errors of
    /// the file. In every case the file holds what it held before the call.
    pub fn execute(&mut self, command: &dyn Command) -> Result<Option<Step>, JournalError> {
        let label = command.label();
        let meta = Meta {
            kind: command.kind(),
            label,
            merge_key: command.merge_key(),
            detail: command.detail(),
        };
        self.run(meta, |edit| command.apply(edit))
    }

    /// Runs a closure as a command. The same as [`execute`](Self::execute)
    /// for an edit that does not need a type of its own.
    ///
    /// # Errors
    ///
    /// As for [`execute`](Self::execute).
    pub fn edit<F>(&mut self, kind: &str, label: &str, apply: F) -> Result<Option<Step>, JournalError>
    where
        F: FnOnce(&mut Edit<'_>) -> Result<(), CommandError>,
    {
        let meta = Meta {
            kind,
            label: label.to_owned(),
            merge_key: None,
            detail: None,
        };
        self.run(meta, apply)
    }

    fn run<F>(&mut self, meta: Meta<'_>, apply: F) -> Result<Option<Step>, JournalError>
    where
        F: FnOnce(&mut Edit<'_>) -> Result<(), CommandError>,
    {
        if meta.kind.is_empty() {
            return Err(JournalError::invalid("a command's kind cannot be empty"));
        }
        let meta = match &self.job {
            Some(job) => Meta {
                label: job.label.clone(),
                merge_key: Some(format!("job|{}", job.key)),
                ..meta
            },
            None => meta,
        };
        let path = self.path.as_path();
        // Dropping the transaction on any early return rolls it back.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .at(path)?;
        let head = current_head(&tx, path, self.revision)?;

        let mut edit = Edit::new(&tx, path, head.last_id);
        apply(&mut edit).map_err(|error| match error.downcast::<JournalError>() {
            Ok(journal_error) => *journal_error,
            Err(other) => JournalError::Command(other),
        })?;
        let (touched, last_id) = edit.finish();

        // A new edit ends the chance to redo.
        tx.execute("DELETE FROM journal_change WHERE seq > ?1", params![head.cursor])
            .at(path)?;
        tx.execute("DELETE FROM journal WHERE seq > ?1", params![head.cursor])
            .at(path)?;

        // Merge into the step before when both carry the same key and that
        // step is still the newest one.
        let merge_into = match (&meta.merge_key, &self.merge) {
            (Some(key), Some((seq, merge_key))) if key == merge_key && *seq == head.cursor => Some(*seq),
            _ => None,
        };
        let seq = merge_into.unwrap_or(head.last_seq.saturating_add(1));
        let now = unix_ms();
        if merge_into.is_some() {
            tx.execute(
                "UPDATE journal SET label = ?2, detail = ?3, at_ms = ?4 WHERE seq = ?1",
                params![seq, meta.label, meta.detail, now],
            )
            .at(path)?;
        } else {
            tx.execute(
                "INSERT INTO journal (seq, kind, label, detail, at_ms, session, bytes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
                params![seq, meta.kind, meta.label, meta.detail, now, self.session],
            )
            .at(path)?;
        }

        let mut changes = Vec::new();
        for ((kind, id), before) in touched {
            let after = read_object(&tx, path, &kind, &id)?;
            if after == before {
                // Put back to what it was within the command: no change.
                continue;
            }
            record_change(&tx, path, seq, &kind, &id, before.as_deref(), after.as_deref())?;
            let effect = Effect::of(before.as_deref(), after.as_deref());
            changes.push(Changed { kind, id, effect });
        }
        if changes.is_empty() {
            return Ok(None);
        }

        let detail_bytes = meta.detail.as_ref().map_or(0, Vec::len);
        tx.execute(
            "UPDATE journal SET bytes = ?2 + (
                 SELECT coalesce(sum(coalesce(length(before), 0) + coalesce(length(after), 0)), 0)
                 FROM journal_change WHERE seq = ?1)
             WHERE seq = ?1",
            params![seq, to_i64(detail_bytes as u64)],
        )
        .at(path)?;

        // Merging can cancel a step out, such as a nudge left after a nudge
        // right. A step that changes nothing is not kept.
        let kept: bool = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM journal_change WHERE seq = ?1)",
                params![seq],
                |row| row.get(0),
            )
            .at(path)?;
        let cursor = if kept {
            seq
        } else {
            tx.execute("DELETE FROM journal WHERE seq = ?1", params![seq])
                .at(path)?;
            seq.saturating_sub(1)
        };
        let kept = kept && trim(&tx, path, cursor, &self.options)? < seq;

        tx.execute(
            "UPDATE head SET cursor = ?1, last_seq = max(last_seq, ?2), revision = revision + 1, last_id = ?3",
            params![cursor, seq, last_id],
        )
        .at(path)?;
        tx.commit().at(path)?;

        self.revision = head.revision.saturating_add(1);
        self.merge = match meta.merge_key {
            Some(key) if kept => Some((seq, key)),
            _ => None,
        };
        Ok(Some(Step {
            seq: to_u64(seq),
            kind: meta.kind.to_owned(),
            label: meta.label,
            changes,
        }))
    }

    /// Takes back the newest step that is not undone. Returns `None` when
    /// there is nothing to undo.
    ///
    /// # Errors
    ///
    /// The errors of the file. The file then holds what it held before the
    /// call.
    pub fn undo(&mut self) -> Result<Option<Step>, JournalError> {
        self.step(true)
    }

    /// Brings back the step that was undone last. Returns `None` when there
    /// is nothing to redo.
    ///
    /// # Errors
    ///
    /// The errors of the file. The file then holds what it held before the
    /// call.
    pub fn redo(&mut self) -> Result<Option<Step>, JournalError> {
        self.step(false)
    }

    fn step(&mut self, back: bool) -> Result<Option<Step>, JournalError> {
        let path = self.path.as_path();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .at(path)?;
        let head = current_head(&tx, path, self.revision)?;
        let Some((seq, kind, label)) = next_entry(&tx, path, head.cursor, back)? else {
            return Ok(None);
        };

        let mut changes = Vec::new();
        {
            let mut statement = tx
                .prepare_cached(
                    "SELECT kind, id, before, after FROM journal_change WHERE seq = ?1 ORDER BY kind, id",
                )
                .at(path)?;
            let mut rows = statement.query(params![seq]).at(path)?;
            while let Some(row) = rows.next().at(path)? {
                let kind: String = row.get(0).at(path)?;
                let id: String = row.get(1).at(path)?;
                let before: Option<Vec<u8>> = row.get(2).at(path)?;
                let after: Option<Vec<u8>> = row.get(3).at(path)?;
                let (from, to) = if back { (after, before) } else { (before, after) };
                // The object must hold what the journal says, or writing the
                // other value would destroy something the journal never saw.
                if read_object(&tx, path, &kind, &id)? != from {
                    return Err(JournalError::Diverged {
                        seq: to_u64(seq),
                        kind,
                        id,
                    });
                }
                write_object(&tx, path, &kind, &id, to.as_deref())?;
                let effect = Effect::of(from.as_deref(), to.as_deref());
                changes.push(Changed { kind, id, effect });
            }
        }

        let cursor = if back { seq.saturating_sub(1) } else { seq };
        tx.execute(
            "UPDATE head SET cursor = ?1, revision = revision + 1",
            params![cursor],
        )
        .at(path)?;
        tx.commit().at(path)?;

        self.revision = head.revision.saturating_add(1);
        self.merge = None;
        Ok(Some(Step {
            seq: to_u64(seq),
            kind,
            label,
            changes,
        }))
    }

    /// The step that [`undo`](Self::undo) would take back, for the Edit
    /// menu. `None` when there is nothing to undo.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn next_undo(&self) -> Result<Option<Entry>, JournalError> {
        self.entries("WHERE seq <= (SELECT cursor FROM head) ORDER BY seq DESC", 1)
            .map(|mut entries| entries.pop())
    }

    /// The step that [`redo`](Self::redo) would bring back, for the Edit
    /// menu. `None` when there is nothing to redo.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn next_redo(&self) -> Result<Option<Entry>, JournalError> {
        self.entries("WHERE seq > (SELECT cursor FROM head) ORDER BY seq", 1)
            .map(|mut entries| entries.pop())
    }

    /// The newest journal entries, newest first, at most `limit` of them.
    /// Undone entries come first and are marked.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn history(&self, limit: usize) -> Result<Vec<Entry>, JournalError> {
        self.entries("ORDER BY seq DESC", limit)
    }

    fn entries(&self, filter: &str, limit: usize) -> Result<Vec<Entry>, JournalError> {
        let path = self.path.as_path();
        let sql = format!(
            "SELECT seq, kind, label, detail, at_ms, session, seq > (SELECT cursor FROM head)
             FROM journal {filter} LIMIT ?1"
        );
        let mut statement = self.conn.prepare_cached(&sql).at(path)?;
        let rows = statement
            .query_map(params![to_i64(limit as u64)], |row| {
                Ok(Entry {
                    seq: to_u64(row.get(0)?),
                    kind: row.get(1)?,
                    label: row.get(2)?,
                    detail: row.get(3)?,
                    at_unix_ms: row.get(4)?,
                    session: to_u64(row.get(5)?),
                    undone: row.get(6)?,
                })
            })
            .at(path)?;
        rows.collect::<rusqlite::Result<Vec<Entry>>>().at(path)
    }

    /// Checks the file from end to end: the database's own structure and the
    /// journal's bookkeeping. Slow on a large file.
    ///
    /// # Errors
    ///
    /// [`JournalError::Damaged`] with what was found, or the errors of
    /// reading the file.
    pub fn check(&self) -> Result<(), JournalError> {
        let path = self.path.as_path();
        let verdict: String = self
            .conn
            .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))
            .at(path)?;
        if verdict != "ok" {
            return Err(JournalError::damaged(path, verdict));
        }
        let head = read_head(&self.conn, path)?;
        let newest: i64 = self
            .conn
            .query_row("SELECT coalesce(max(seq), 0) FROM journal", [], |row| row.get(0))
            .at(path)?;
        if head.cursor < 0 || head.cursor > head.last_seq || newest > head.last_seq {
            return Err(JournalError::damaged(
                path,
                format!(
                    "the journal stands at entry {} of {} and its newest entry is {newest}",
                    head.cursor, head.last_seq
                ),
            ));
        }
        let orphans: i64 = self
            .conn
            .query_row(
                "SELECT count(*) FROM journal_change WHERE seq NOT IN (SELECT seq FROM journal)",
                [],
                |row| row.get(0),
            )
            .at(path)?;
        if orphans > 0 {
            return Err(JournalError::damaged(
                path,
                format!("{orphans} recorded changes belong to no journal entry"),
            ));
        }
        Ok(())
    }

    /// Closes the file after folding the write-ahead side file into it, so
    /// the workspace is one complete file on disk. Dropping the handle does
    /// the same and cannot report a failure.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn close(self) -> Result<(), JournalError> {
        let WorkspaceFile { conn, path, .. } = self;
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .optional()
            .at(&path)?;
        conn.close()
            .map_err(|(_, source)| JournalError::storage(&path, source))
    }
}

/// Whether the file is new and empty. An existing workspace gives `false`,
/// and anything else is an error.
fn inspect(conn: &Connection, path: &Path) -> Result<bool, JournalError> {
    let application_id: i64 = conn
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .at(path)?;
    let tables: i64 = conn
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .at(path)?;
    if application_id == 0 && tables == 0 {
        return Ok(true);
    }
    if application_id != APPLICATION_ID {
        return Err(JournalError::NotAWorkspace(path.to_path_buf()));
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .at(path)?;
    if version > FORMAT_VERSION {
        return Err(JournalError::NewerFormat {
            path: path.to_path_buf(),
            found: version,
            supported: FORMAT_VERSION,
        });
    }
    if version < 1 {
        return Err(JournalError::NotAWorkspace(path.to_path_buf()));
    }
    Ok(false)
}

pub(crate) fn read_head(conn: &Connection, path: &Path) -> Result<Head, JournalError> {
    conn.prepare_cached("SELECT cursor, last_seq, revision, session, last_id FROM head")
        .at(path)?
        .query_row([], |row| {
            Ok(Head {
                cursor: row.get(0)?,
                last_seq: row.get(1)?,
                revision: row.get(2)?,
                session: row.get(3)?,
                last_id: row.get(4)?,
            })
        })
        .at(path)
}

/// Reads the head inside a write transaction and refuses to go on when
/// another handle changed the objects since this one last looked.
pub(crate) fn current_head(tx: &Transaction<'_>, path: &Path, expected: i64) -> Result<Head, JournalError> {
    let head = read_head(tx, path)?;
    if head.revision != expected {
        return Err(JournalError::ChangedElsewhere {
            expected: to_u64(expected),
            found: to_u64(head.revision),
        });
    }
    Ok(head)
}

/// The entry an undo (`back`) or a redo would act on: its number, kind and
/// label.
fn next_entry(
    conn: &Connection,
    path: &Path,
    cursor: i64,
    back: bool,
) -> Result<Option<(i64, String, String)>, JournalError> {
    let sql = if back {
        "SELECT seq, kind, label FROM journal WHERE seq <= ?1 ORDER BY seq DESC LIMIT 1"
    } else {
        "SELECT seq, kind, label FROM journal WHERE seq > ?1 ORDER BY seq LIMIT 1"
    };
    conn.prepare_cached(sql)
        .at(path)?
        .query_row(params![cursor], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional()
        .at(path)
}

/// Adds one object's change to a journal entry. When the entry already
/// holds a change to that object, the two become one: the older "before"
/// with the newer "after", or nothing when those are equal.
fn record_change(
    conn: &Connection,
    path: &Path,
    seq: i64,
    kind: &str,
    id: &str,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
) -> Result<(), JournalError> {
    let earlier: Option<Option<Vec<u8>>> = conn
        .prepare_cached("SELECT before FROM journal_change WHERE seq = ?1 AND kind = ?2 AND id = ?3")
        .at(path)?
        .query_row(params![seq, kind, id], |row| row.get(0))
        .optional()
        .at(path)?;
    match earlier {
        None => conn
            .prepare_cached(
                "INSERT INTO journal_change (seq, kind, id, before, after) VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .at(path)?
            .execute(params![seq, kind, id, before, after])
            .at(path)?,
        Some(first) if first.as_deref() == after => conn
            .prepare_cached("DELETE FROM journal_change WHERE seq = ?1 AND kind = ?2 AND id = ?3")
            .at(path)?
            .execute(params![seq, kind, id])
            .at(path)?,
        Some(_) => conn
            .prepare_cached("UPDATE journal_change SET after = ?4 WHERE seq = ?1 AND kind = ?2 AND id = ?3")
            .at(path)?
            .execute(params![seq, kind, id, after])
            .at(path)?,
    };
    Ok(())
}

/// Drops the oldest applied steps that are past the limits in `options`.
/// Returns the number of the newest entry dropped, or 0 when none was.
fn trim(conn: &Connection, path: &Path, cursor: i64, options: &Options) -> Result<i64, JournalError> {
    if options.history_limit.is_none() && options.history_bytes.is_none() {
        return Ok(0);
    }
    let limit = options.history_limit.map_or(i64::MAX, to_i64);
    let bytes = options.history_bytes.map_or(i64::MAX, to_i64);
    // Newest first: an entry goes when it is past the count, or when it and
    // everything newer are past the bytes. The newest is exempt from the
    // byte cap, so the last step can always be undone.
    let newest_dropped: Option<i64> = conn
        .prepare_cached(
            "SELECT seq FROM (
                 SELECT seq,
                        sum(bytes) OVER (ORDER BY seq DESC) AS running,
                        row_number() OVER (ORDER BY seq DESC) AS position
                 FROM journal WHERE seq <= ?1)
             WHERE position > ?2 OR (running > ?3 AND position > 1)
             ORDER BY seq DESC LIMIT 1",
        )
        .at(path)?
        .query_row(params![cursor, limit, bytes], |row| row.get(0))
        .optional()
        .at(path)?;
    let Some(newest_dropped) = newest_dropped else {
        return Ok(0);
    };
    conn.execute(
        "DELETE FROM journal_change WHERE seq <= ?1",
        params![newest_dropped],
    )
    .at(path)?;
    conn.execute("DELETE FROM journal WHERE seq <= ?1", params![newest_dropped])
        .at(path)?;
    Ok(newest_dropped)
}

pub(crate) fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

pub(crate) fn to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or_default()
}

fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
