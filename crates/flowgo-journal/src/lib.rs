//! FlowGo's workspace file: every edit is written to disk as it is made, and
//! every edit can be undone.
//!
//! A [`WorkspaceFile`] is a single SQLite database in write-ahead mode. It
//! holds two things:
//!
//! * **Objects.** Everything the user can edit (a gate, a compensation
//!   matrix, a sample's group, a layout) is an object named by a kind and an
//!   id, such as `("gate", "17")`. Its value is bytes that only the owner of
//!   that kind reads, so this crate knows nothing about gates or matrices.
//! * **The journal.** Objects change only through a [`Command`]. The command
//!   and the before and after value of every object it touched are written
//!   in the same transaction as the change itself.
//!
//! That gives the two properties FlowGo promises:
//!
//! * **Nothing is lost.** There is no save step. When a command returns it
//!   is on disk, and a crash, a kill or a power cut leaves the file holding
//!   every command that returned, each one whole. The tests kill a writing
//!   process at random moments and cut the write-ahead file at every length
//!   to check this.
//! * **Everything can be undone.** [`WorkspaceFile::undo`] and
//!   [`WorkspaceFile::redo`] write the recorded values back. They run no
//!   feature code, so a command needs no hand-written inverse and an undo
//!   cannot go wrong in a way the command's author did not foresee. The undo
//!   history is in the file and is still there after the app is reopened.
//!
//! The undo history has an end, so a state worth keeping can be saved as a
//! named version: [`WorkspaceFile::save_version`] and
//! [`WorkspaceFile::go_back_to`]. [`WorkspaceFile::copy_to`] writes the whole
//! workspace to a second file while it is open.
//!
//! # Adding an edit
//!
//! Implement [`Command`] for a type that holds the edit's arguments, and in
//! `apply` put and delete objects through the [`Edit`] it is given. Then call
//! [`WorkspaceFile::execute`]. The [`Step`] that comes back, from `execute`,
//! `undo` and `redo` alike, lists the objects that changed, so the engine can
//! load them again and recompute what depends on them.
//!
//! Keep objects small: one per gate, not one per sample. A step records the
//! whole value of every object it changes.
//!
//! # On disk
//!
//! While a workspace is open, two side files sit next to it, ending in
//! `-wal` and `-shm`. The newest edits are in the `-wal` file until they are
//! folded into the main file, which happens as the file grows and when the
//! workspace is closed. After a crash the side files stay, and the next open
//! folds them in. Copying a workspace while it is open, or after a crash and
//! before the next open, must take the `-wal` file along. Write-ahead mode
//! needs a local drive; it does not work on a network share.

mod edit;
mod error;
mod file;
mod versions;

pub use edit::{Command, Edit, Effect};
pub use error::{CommandError, JournalError};
pub use file::{Changed, Durability, Entry, Job, Options, Step, WorkspaceFile};
pub use versions::{Version, WentBack};
