//! Named versions, going back to one, and copies of the file.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_journal::{JournalError, WorkspaceFile};

/// A folder that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flowgo-versions-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(workspace: &mut WorkspaceFile, kind: &str, id: &str, value: &str) {
    workspace
        .edit("set", &format!("Set {kind} {id}"), |edit| {
            edit.put(kind, id, value.as_bytes())?;
            Ok(())
        })
        .unwrap();
}

fn delete(workspace: &mut WorkspaceFile, kind: &str, id: &str) {
    workspace
        .edit("delete", &format!("Delete {kind} {id}"), |edit| {
            edit.delete(kind, id)?;
            Ok(())
        })
        .unwrap();
}

/// Every object of the two kinds these tests use.
fn all(workspace: &WorkspaceFile) -> BTreeMap<(String, String), String> {
    let mut found = BTreeMap::new();
    for kind in ["gate", "layout"] {
        workspace
            .for_each(kind, |id, value| {
                found.insert(
                    (kind.to_owned(), id.to_owned()),
                    String::from_utf8(value.to_vec()).unwrap(),
                );
            })
            .unwrap();
    }
    found
}

fn names(workspace: &WorkspaceFile) -> Vec<String> {
    workspace
        .versions()
        .unwrap()
        .into_iter()
        .map(|v| v.name)
        .collect()
}

/// A workspace with a version "first", edited since: one object changed, one
/// deleted, one added.
fn edited(dir: &TempDir) -> (WorkspaceFile, u64) {
    let mut workspace = WorkspaceFile::open(dir.file("w.flowgo")).unwrap();
    put(&mut workspace, "gate", "1", "a");
    put(&mut workspace, "gate", "2", "b");
    put(&mut workspace, "layout", "1", "page");
    let first = workspace.save_version("  first ").unwrap();
    assert_eq!(first.name, "first");
    assert!(first.current && !first.automatic);
    put(&mut workspace, "gate", "1", "changed");
    delete(&mut workspace, "gate", "2");
    put(&mut workspace, "gate", "3", "new");
    (workspace, first.id)
}

#[test]
fn saving_a_version_is_no_edit() {
    let dir = TempDir::new();
    let mut workspace = WorkspaceFile::open(dir.file("w.flowgo")).unwrap();
    assert!(workspace.versions().unwrap().is_empty());
    put(&mut workspace, "gate", "1", "a");
    let revision = workspace.revision();
    workspace.save_version("one").unwrap();
    assert_eq!(workspace.revision(), revision);
    assert_eq!(workspace.history(10).unwrap().len(), 1);
    assert_eq!(workspace.next_undo().unwrap().unwrap().label, "Set gate 1");
    // An edit can follow, and the version is no longer what is open.
    put(&mut workspace, "gate", "1", "b");
    assert!(!workspace.versions().unwrap()[0].current);
}

#[test]
fn going_back_restores_every_object_and_keeps_the_work() {
    let dir = TempDir::new();
    let (mut workspace, first) = edited(&dir);
    let work = all(&workspace);

    let went = workspace.go_back_to(first).unwrap().unwrap();
    assert_eq!(went.step.label, "Go back to version first");
    assert_eq!(went.step.changes.len(), 3);
    let back = all(&workspace);
    assert_eq!(back.len(), 3);
    assert_eq!(back[&("gate".into(), "1".into())], "a");
    assert_eq!(back[&("gate".into(), "2".into())], "b");

    // The work is a version of its own, and one undo brings it back too.
    let kept = went.kept.unwrap();
    assert!(kept.automatic && !kept.current);
    assert_eq!(names(&workspace), ["Before going back to first", "first"]);
    assert!(workspace.versions().unwrap()[1].current);
    workspace.undo().unwrap().unwrap();
    assert_eq!(all(&workspace), work);
    workspace.redo().unwrap().unwrap();
    assert_eq!(all(&workspace), back);

    // It also comes back from the version, after edits and a reopening.
    put(&mut workspace, "gate", "9", "later");
    workspace.close().unwrap();
    let mut workspace = WorkspaceFile::open(dir.file("w.flowgo")).unwrap();
    workspace.go_back_to(kept.id).unwrap().unwrap();
    assert_eq!(all(&workspace), work);
    workspace.check().unwrap();
}

#[test]
fn work_that_a_version_holds_already_is_not_kept_twice() {
    let dir = TempDir::new();
    let (mut workspace, first) = edited(&dir);
    let second = workspace.save_version("second").unwrap();
    for _ in 0..3 {
        assert_eq!(workspace.go_back_to(first).unwrap().unwrap().kept, None);
        assert_eq!(workspace.go_back_to(second.id).unwrap().unwrap().kept, None);
    }
    assert_eq!(names(&workspace), ["second", "first"]);
    // Already there: nothing to do, nothing left behind.
    let revision = workspace.revision();
    assert_eq!(workspace.go_back_to(second.id).unwrap(), None);
    assert_eq!(workspace.revision(), revision);
    assert_eq!(names(&workspace), ["second", "first"]);
}

#[test]
fn ids_given_out_since_a_version_are_not_reused() {
    let dir = TempDir::new();
    let mut workspace = WorkspaceFile::open(dir.file("w.flowgo")).unwrap();
    put(&mut workspace, "gate", "x", "a");
    let version = workspace.save_version("start").unwrap();
    let mut given = Vec::new();
    for round in 0..2 {
        workspace
            .edit("new", "New", |edit| {
                given.push(edit.new_id());
                edit.put("gate", &format!("n{round}"), b"v")?;
                Ok(())
            })
            .unwrap();
        workspace.go_back_to(version.id).unwrap().unwrap();
    }
    assert!(given[1] > given[0]);
}

#[test]
fn removing_a_version_leaves_the_others_whole() {
    let dir = TempDir::new();
    let (mut workspace, first) = edited(&dir);
    let second = workspace.save_version("second").unwrap();
    let work = all(&workspace);
    assert!(workspace.remove_version(first).unwrap());
    assert!(!workspace.remove_version(first).unwrap());
    assert!(matches!(
        workspace.go_back_to(first),
        Err(JournalError::Invalid(_))
    ));
    put(&mut workspace, "gate", "1", "again");
    workspace.go_back_to(second.id).unwrap().unwrap();
    assert_eq!(all(&workspace), work);
}

#[test]
fn a_version_needs_a_name() {
    let dir = TempDir::new();
    let mut workspace = WorkspaceFile::open(dir.file("w.flowgo")).unwrap();
    assert!(workspace.save_version("  ").is_err());
    assert!(workspace.save_version(&"x".repeat(201)).is_err());
    assert!(workspace.go_back_to(1).is_err());
    assert!(!workspace.remove_version(1).unwrap());
    assert!(workspace.versions().unwrap().is_empty());
}

#[test]
fn a_version_is_not_saved_over_edits_this_handle_has_not_seen() {
    let dir = TempDir::new();
    let mut one = WorkspaceFile::open(dir.file("w.flowgo")).unwrap();
    let mut two = WorkspaceFile::open(dir.file("w.flowgo")).unwrap();
    put(&mut two, "gate", "1", "a");
    assert!(matches!(
        one.save_version("v"),
        Err(JournalError::ChangedElsewhere { .. })
    ));
    one.refresh().unwrap();
    one.save_version("v").unwrap();
}

#[test]
fn a_copy_is_whole_and_apart() {
    let dir = TempDir::new();
    let (mut workspace, first) = edited(&dir);
    let work = all(&workspace);
    let target = dir.file("copy.flowgo");
    // Taken while the newest edits are still in the write-ahead file.
    workspace.copy_to(&target).unwrap();
    put(&mut workspace, "gate", "1", "only in the original");

    let mut copy = WorkspaceFile::open(&target).unwrap();
    copy.check().unwrap();
    assert_eq!(all(&copy), work);
    // Its versions and its undo history came along.
    copy.undo().unwrap().unwrap();
    copy.redo().unwrap().unwrap();
    copy.go_back_to(first).unwrap().unwrap();
    assert_eq!(
        workspace.get("gate", "1").unwrap().unwrap(),
        b"only in the original"
    );
    assert!(!dir.file("copy.flowgo.part").exists());
}

#[test]
fn a_copy_replaces_nothing() {
    let dir = TempDir::new();
    let (workspace, _) = edited(&dir);
    let target = dir.file("taken.flowgo");
    fs::write(&target, b"mine").unwrap();
    assert!(workspace.copy_to(&target).is_err());
    assert!(workspace.copy_to(workspace.path()).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"mine");
    // Nor does it land beside a write-ahead file that is not its own.
    fs::write(dir.file("other.flowgo-wal"), b"left").unwrap();
    assert!(workspace.copy_to(&dir.file("other.flowgo")).is_err());
    assert!(!dir.file("other.flowgo").exists());
    assert!(workspace.copy_to(&dir.file("no-folder/x.flowgo")).is_err());
}
