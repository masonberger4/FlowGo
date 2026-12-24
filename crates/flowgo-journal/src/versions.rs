//! Named versions of a workspace, and copies of its file.
//!
//! A version holds every object as it was when the version was saved. It
//! lives in the workspace file, apart from the objects and the undo history:
//! saving or removing one is no step of undo and leaves the revision alone.
//! Each distinct value of an object is stored once however many versions hold
//! it, so a version costs about the size of what changed since the one before.
//!
//! The tables are made when the first version is saved. A FlowGo from before
//! versions opens such a file, edits it and leaves the versions as they are,
//! so they need no new format number.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::edit::At;
use crate::error::JournalError;
use crate::file::{Step, WorkspaceFile, current_head, read_head, to_u64, unix_ms};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS version (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    automatic INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS version_value (
    value_id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    value BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS version_value_object ON version_value (kind, id);
CREATE TABLE IF NOT EXISTS version_object (
    version INTEGER NOT NULL,
    value_id INTEGER NOT NULL,
    PRIMARY KEY (version, value_id)
) WITHOUT ROWID;
";

/// The longest name a version can have, in characters.
const NAME_LIMIT: usize = 200;

/// A saved version of the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// The version's number. Never reused.
    pub id: u64,
    /// The name it was saved under. Two versions can share one.
    pub name: String,
    /// When it was saved, in milliseconds since 1970-01-01 UTC.
    pub at_unix_ms: i64,
    /// Whether FlowGo saved it by itself, before going back to another.
    pub automatic: bool,
    /// Whether nothing was edited since it was saved or gone back to.
    pub current: bool,
}

/// What going back to a version did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WentBack {
    /// The step, which undo takes back.
    pub step: Step,
    /// The version that now holds what the workspace was before. `None` when
    /// an earlier version already held exactly that.
    pub kept: Option<Version>,
}

impl WorkspaceFile {
    /// The saved versions, newest first.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn versions(&self) -> Result<Vec<Version>, JournalError> {
        if !has_versions(&self.conn, &self.path)? {
            return Ok(Vec::new());
        }
        let mut statement = self
            .conn
            .prepare_cached(
                "SELECT id, name, at_ms, automatic, revision = (SELECT revision FROM head)
                 FROM version ORDER BY id DESC",
            )
            .at(&self.path)?;
        let rows = statement.query_map([], read_version).at(&self.path)?;
        rows.collect::<rusqlite::Result<Vec<Version>>>().at(&self.path)
    }

    /// Saves every object as it is now under a name.
    ///
    /// # Errors
    ///
    /// When the name is empty or too long, when the file was changed through
    /// another handle, or when it cannot be written.
    pub fn save_version(&mut self, name: &str) -> Result<Version, JournalError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(JournalError::invalid("a version needs a name"));
        }
        if name.chars().count() > NAME_LIMIT {
            return Err(JournalError::invalid(format!(
                "a version's name can have at most {NAME_LIMIT} characters"
            )));
        }
        let path = self.path.as_path();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .at(path)?;
        let head = current_head(&tx, path, self.revision)?;
        tx.execute_batch(SCHEMA).at(path)?;
        let id = store(&tx, path, name, head.revision, false)?;
        let version = find(&tx, path, id)?;
        tx.commit().at(path)?;
        Ok(version)
    }

    /// Removes a version for good. The workspace and its undo history stay
    /// as they are. Returns whether there was one to remove.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn remove_version(&mut self, id: u64) -> Result<bool, JournalError> {
        let path = self.path.as_path();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .at(path)?;
        if !has_versions(&tx, path)? {
            return Ok(false);
        }
        let removed = remove(&tx, path, key(id))?;
        tx.commit().at(path)?;
        Ok(removed)
    }

    /// Makes the workspace what it was when a version was saved, as one step
    /// of undo. What it was until now is saved first, as a version of its
    /// own, unless a version holds exactly that already. Both happen or
    /// neither does. Returns `None` when the workspace is the same as the
    /// version, and then changes nothing.
    ///
    /// # Errors
    ///
    /// When there is no such version, when the file was changed through
    /// another handle, or when it cannot be written.
    pub fn go_back_to(&mut self, id: u64) -> Result<Option<WentBack>, JournalError> {
        let path = self.path.clone();
        let id = key(id);
        if !has_versions(&self.conn, &path)? {
            return Err(no_version());
        }
        let name = find(&self.conn, &path, id)?.name;
        let mut kept = None;
        let step = self.edit("version.restore", &format!("Go back to version {name}"), |edit| {
            let conn = edit.conn();
            // Read again under the write lock.
            find(conn, &path, id)?;
            let head = read_head(conn, &path)?;
            let before = store(
                conn,
                &path,
                &format!("Before going back to {name}"),
                head.revision,
                true,
            )?;
            // The two versions share the values that are the same in both,
            // so what differs is found without reading a value.
            for (kind, object, _) in only_in(conn, &path, before, id)? {
                edit.delete(&kind, &object)?;
            }
            for (kind, object, value_id) in only_in(conn, &path, id, before)? {
                let value: Vec<u8> = conn
                    .prepare_cached("SELECT value FROM version_value WHERE value_id = ?1")
                    .at(&path)?
                    .query_row(params![value_id], |row| row.get(0))
                    .at(&path)?;
                edit.put(&kind, &object, &value)?;
            }
            if held_elsewhere(conn, &path, before)? {
                remove(conn, &path, before)?;
            } else {
                kept = Some(find(conn, &path, before)?);
            }
            // The edit below moves the revision on by one.
            conn.execute(
                "UPDATE version SET revision = ?2 WHERE id = ?1",
                params![id, head.revision.saturating_add(1)],
            )
            .at(&path)?;
            Ok(())
        })?;
        Ok(step.map(|step| WentBack {
            step,
            kept: kept.map(|version| Version {
                current: false,
                ..version
            }),
        }))
    }

    /// Writes the workspace as it is now to a new file, with its versions and
    /// its undo history. This handle stays on its own file. The copy appears
    /// under its name only when it is whole.
    ///
    /// # Errors
    ///
    /// When something is there already, or the copy cannot be written.
    pub fn copy_to(&self, target: &Path) -> Result<(), JournalError> {
        let failed = |source: std::io::Error| JournalError::Storage {
            path: target.to_path_buf(),
            source: Box::new(source),
        };
        // A write-ahead file left from another workspace of that name would
        // be folded into the copy when it is opened.
        for taken in [
            target.to_path_buf(),
            beside(target, "-wal"),
            beside(target, "-journal"),
        ] {
            if taken.try_exists().map_err(failed)? {
                return Err(JournalError::invalid(format!(
                    "{} already exists",
                    taken.display()
                )));
            }
        }
        let part = beside(target, ".part");
        let written = (|| {
            match fs::remove_file(&part) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(failed(error)),
                _ => {}
            }
            let name = part
                .to_str()
                .ok_or_else(|| JournalError::invalid("the copy's path cannot be written as text"))?;
            self.conn.execute("VACUUM INTO ?1", params![name]).at(target)?;
            // The database engine leaves flushing the copy to the caller.
            fs::OpenOptions::new()
                .write(true)
                .open(&part)
                .and_then(|file| file.sync_all())
                .map_err(failed)?;
            fs::rename(&part, target).map_err(failed)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&part);
        }
        written
    }
}

/// The path with something added to the end of the file's name.
fn beside(path: &Path, ending: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(ending);
    PathBuf::from(name)
}

fn key(id: u64) -> i64 {
    // Numbers start at 1, so 0 finds nothing.
    i64::try_from(id).unwrap_or(0)
}

fn no_version() -> JournalError {
    JournalError::invalid("this version is not in the workspace any more")
}

fn has_versions(conn: &Connection, path: &Path) -> Result<bool, JournalError> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'version')",
        [],
        |row| row.get(0),
    )
    .at(path)
}

fn read_version(row: &rusqlite::Row<'_>) -> rusqlite::Result<Version> {
    Ok(Version {
        id: to_u64(row.get(0)?),
        name: row.get(1)?,
        at_unix_ms: row.get(2)?,
        automatic: row.get(3)?,
        current: row.get(4)?,
    })
}

fn find(conn: &Connection, path: &Path, id: i64) -> Result<Version, JournalError> {
    conn.prepare_cached(
        "SELECT id, name, at_ms, automatic, revision = (SELECT revision FROM head)
         FROM version WHERE id = ?1",
    )
    .at(path)?
    .query_row(params![id], read_version)
    .optional()
    .at(path)?
    .ok_or_else(no_version)
}

/// Stores the objects as they are now as a new version and returns its id.
fn store(
    conn: &Connection,
    path: &Path,
    name: &str,
    revision: i64,
    automatic: bool,
) -> Result<i64, JournalError> {
    conn.execute(
        "INSERT INTO version (name, at_ms, revision, automatic) VALUES (?1, ?2, ?3, ?4)",
        params![name, unix_ms(), revision, automatic],
    )
    .at(path)?;
    let id = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO version_value (kind, id, value)
         SELECT o.kind, o.id, o.value FROM object o WHERE NOT EXISTS (
             SELECT 1 FROM version_value v WHERE v.kind = o.kind AND v.id = o.id AND v.value = o.value)",
        [],
    )
    .at(path)?;
    conn.execute(
        "INSERT INTO version_object (version, value_id)
         SELECT ?1, v.value_id FROM object o
         JOIN version_value v ON v.kind = o.kind AND v.id = o.id AND v.value = o.value",
        params![id],
    )
    .at(path)?;
    Ok(id)
}

fn remove(conn: &Connection, path: &Path, id: i64) -> Result<bool, JournalError> {
    let removed = conn
        .execute("DELETE FROM version WHERE id = ?1", params![id])
        .at(path)?;
    conn.execute("DELETE FROM version_object WHERE version = ?1", params![id])
        .at(path)?;
    conn.execute(
        "DELETE FROM version_value WHERE value_id NOT IN (SELECT value_id FROM version_object)",
        [],
    )
    .at(path)?;
    Ok(removed > 0)
}

/// The objects whose value in version `a` is not their value in version `b`,
/// by kind and id, each with the number of the value it has in `a`.
fn only_in(
    conn: &Connection,
    path: &Path,
    a: i64,
    b: i64,
) -> Result<Vec<(String, String, i64)>, JournalError> {
    let mut statement = conn
        .prepare_cached(
            "SELECT v.kind, v.id, v.value_id FROM version_object o JOIN version_value v USING (value_id)
             WHERE o.version = ?1 AND NOT EXISTS (
                 SELECT 1 FROM version_object p WHERE p.version = ?2 AND p.value_id = o.value_id)
             ORDER BY v.kind, v.id",
        )
        .at(path)?;
    let rows = statement
        .query_map(params![a, b], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .at(path)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().at(path)
}

/// Whether another version holds exactly the same objects as this one.
fn held_elsewhere(conn: &Connection, path: &Path, id: i64) -> Result<bool, JournalError> {
    conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM version w WHERE w.id <> ?1
             AND (SELECT count(*) FROM version_object WHERE version = w.id)
               = (SELECT count(*) FROM version_object WHERE version = ?1)
             AND NOT EXISTS (
                 SELECT 1 FROM version_object o WHERE o.version = ?1 AND NOT EXISTS (
                     SELECT 1 FROM version_object p WHERE p.version = w.id AND p.value_id = o.value_id)))",
        params![id],
        |row| row.get(0),
    )
    .at(path)
}
