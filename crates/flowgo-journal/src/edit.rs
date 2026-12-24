//! Commands, and the view of the workspace a command edits through.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{CommandError, JournalError};

/// One edit to the workspace, as the user sees it: one step of undo.
///
/// A command describes its edit by putting and deleting objects through the
/// [`Edit`] it is given. It never writes an inverse. The journal keeps the
/// value each object had before the command and the value it has after, and
/// undo and redo write those values back.
///
/// # Example
///
/// ```
/// use flowgo_journal::{Command, CommandError, Edit};
///
/// struct RenameGate {
///     id: String,
///     name: String,
/// }
///
/// impl Command for RenameGate {
///     fn kind(&self) -> &str {
///         "gate.rename"
///     }
///     fn label(&self) -> String {
///         format!("Rename gate to {}", self.name)
///     }
///     fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
///         if !edit.contains("gate", &self.id)? {
///             return Err(format!("there is no gate {}", self.id).into());
///         }
///         edit.put("gate", &self.id, self.name.as_bytes())?;
///         Ok(())
///     }
/// }
/// ```
pub trait Command {
    /// A stable name for this type of command, such as `gate.create`. It is
    /// stored with the journal entry and is not shown to the user.
    fn kind(&self) -> &str;

    /// What the Edit menu shows after "Undo", such as `Move gate Lymphocytes`.
    fn label(&self) -> String;

    /// Commands that follow one another with the same key become one step of
    /// undo, such as each arrow-key nudge of the same gate. `None`, the
    /// default, always starts a new step.
    fn merge_key(&self) -> Option<String> {
        None
    }

    /// The command's own arguments, kept with the journal entry as a record
    /// of what was asked. The journal never reads them back.
    fn detail(&self) -> Option<Vec<u8>> {
        None
    }

    /// Does the edit. Returning an error undoes everything this call did.
    ///
    /// # Errors
    ///
    /// Whatever stops the command, such as an object it needs that is gone.
    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError>;
}

/// The value each object a command touched had before the command, by kind
/// and id. `None` means the object did not exist.
pub(crate) type Touched = BTreeMap<(String, String), Option<Vec<u8>>>;

/// The workspace as a command sees it while it runs.
///
/// Reads see what the command has written so far. Nothing is kept unless the
/// command returns `Ok`.
pub struct Edit<'a> {
    conn: &'a Connection,
    path: &'a Path,
    touched: Touched,
    last_id: i64,
}

impl<'a> Edit<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path, last_id: i64) -> Edit<'a> {
        Edit {
            conn,
            path,
            touched: BTreeMap::new(),
            last_id,
        }
    }

    /// The database, for tables beside the objects. The objects themselves
    /// change only through this edit.
    pub(crate) fn conn(&self) -> &'a Connection {
        self.conn
    }

    /// The value of an object, or `None` when there is no such object.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn get(&self, kind: &str, id: &str) -> Result<Option<Vec<u8>>, JournalError> {
        read_object(self.conn, self.path, kind, id)
    }

    /// Whether an object exists.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn contains(&self, kind: &str, id: &str) -> Result<bool, JournalError> {
        object_exists(self.conn, self.path, kind, id)
    }

    /// The ids of every object of a kind, in order.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn ids(&self, kind: &str) -> Result<Vec<String>, JournalError> {
        list_ids(self.conn, self.path, kind)
    }

    /// Creates an object or replaces its value. Writing the value an object
    /// already has changes nothing.
    ///
    /// # Errors
    ///
    /// When the kind or the id is empty, or the file cannot be written.
    pub fn put(&mut self, kind: &str, id: &str, value: &[u8]) -> Result<(), JournalError> {
        check_key(kind, id)?;
        let current = read_object(self.conn, self.path, kind, id)?;
        if current.as_deref() == Some(value) {
            return Ok(());
        }
        write_object(self.conn, self.path, kind, id, Some(value))?;
        self.remember(kind, id, current);
        Ok(())
    }

    /// Deletes an object. Returns whether there was one to delete.
    ///
    /// # Errors
    ///
    /// When the kind or the id is empty, or the file cannot be written.
    pub fn delete(&mut self, kind: &str, id: &str) -> Result<bool, JournalError> {
        check_key(kind, id)?;
        let Some(current) = read_object(self.conn, self.path, kind, id)? else {
            return Ok(false);
        };
        write_object(self.conn, self.path, kind, id, None)?;
        self.remember(kind, id, Some(current));
        Ok(true)
    }

    /// A number this workspace has never given out before, for naming a new
    /// object. Numbers are not reused after an undo. A number taken by a
    /// command that fails or changes nothing may be given out again.
    pub fn new_id(&mut self) -> u64 {
        self.last_id = self.last_id.saturating_add(1);
        u64::try_from(self.last_id).unwrap_or_default()
    }

    /// Keeps the value an object had the first time this command touched it.
    fn remember(&mut self, kind: &str, id: &str, before: Option<Vec<u8>>) {
        self.touched
            .entry((kind.to_owned(), id.to_owned()))
            .or_insert(before);
    }

    /// The objects the command touched with the value each had before, and
    /// the last id given out.
    pub(crate) fn finish(self) -> (Touched, i64) {
        (self.touched, self.last_id)
    }
}

/// How one object changed in a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Effect {
    /// The object did not exist before the step and exists now.
    Created,
    /// The object has a new value.
    Updated,
    /// The object existed before the step and is gone now.
    Removed,
}

impl Effect {
    pub(crate) fn of(from: Option<&[u8]>, to: Option<&[u8]>) -> Effect {
        match (from.is_some(), to.is_some()) {
            (false, true) => Effect::Created,
            (true, true) => Effect::Updated,
            _ => Effect::Removed,
        }
    }
}

fn check_key(kind: &str, id: &str) -> Result<(), JournalError> {
    if kind.is_empty() {
        return Err(JournalError::invalid("an object's kind cannot be empty"));
    }
    if id.is_empty() {
        return Err(JournalError::invalid("an object's id cannot be empty"));
    }
    Ok(())
}

/// Turns a database error into a journal error that names the file.
pub(crate) trait At<T> {
    fn at(self, path: &Path) -> Result<T, JournalError>;
}

impl<T> At<T> for rusqlite::Result<T> {
    fn at(self, path: &Path) -> Result<T, JournalError> {
        self.map_err(|source| JournalError::storage(path, source))
    }
}

pub(crate) fn read_object(
    conn: &Connection,
    path: &Path,
    kind: &str,
    id: &str,
) -> Result<Option<Vec<u8>>, JournalError> {
    conn.prepare_cached("SELECT value FROM object WHERE kind = ?1 AND id = ?2")
        .at(path)?
        .query_row(params![kind, id], |row| row.get(0))
        .optional()
        .at(path)
}

pub(crate) fn object_exists(
    conn: &Connection,
    path: &Path,
    kind: &str,
    id: &str,
) -> Result<bool, JournalError> {
    conn.prepare_cached("SELECT EXISTS (SELECT 1 FROM object WHERE kind = ?1 AND id = ?2)")
        .at(path)?
        .query_row(params![kind, id], |row| row.get(0))
        .at(path)
}

pub(crate) fn list_ids(conn: &Connection, path: &Path, kind: &str) -> Result<Vec<String>, JournalError> {
    let mut statement = conn
        .prepare_cached("SELECT id FROM object WHERE kind = ?1 ORDER BY id")
        .at(path)?;
    let rows = statement.query_map(params![kind], |row| row.get(0)).at(path)?;
    rows.collect::<rusqlite::Result<Vec<String>>>().at(path)
}

/// Writes an object's value, or deletes the object when `value` is `None`.
pub(crate) fn write_object(
    conn: &Connection,
    path: &Path,
    kind: &str,
    id: &str,
    value: Option<&[u8]>,
) -> Result<(), JournalError> {
    match value {
        Some(value) => conn
            .prepare_cached(
                "INSERT INTO object (kind, id, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT (kind, id) DO UPDATE SET value = excluded.value",
            )
            .at(path)?
            .execute(params![kind, id, value])
            .at(path)?,
        None => conn
            .prepare_cached("DELETE FROM object WHERE kind = ?1 AND id = ?2")
            .at(path)?
            .execute(params![kind, id])
            .at(path)?,
    };
    Ok(())
}
