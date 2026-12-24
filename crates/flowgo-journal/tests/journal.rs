//! What the workspace file promises, one behavior at a time: commands, undo
//! and redo, merging, the history limits, and the files it refuses.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_journal::{
    Changed, Command, CommandError, Durability, Edit, Effect, Job, JournalError, Options, WorkspaceFile,
};

/// A folder that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flowgo-journal-test-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("test.flowgo")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn options() -> Options {
    let mut options = Options::default();
    options.durability = Durability::ProcessKill;
    options
}

fn open(path: &Path) -> WorkspaceFile {
    WorkspaceFile::open_with(path, options()).unwrap()
}

/// Sets one object as one command.
fn put(workspace: &mut WorkspaceFile, id: &str, value: &str) {
    let step = workspace
        .edit("gate.set", &format!("Set gate {id}"), |edit| {
            edit.put("gate", id, value.as_bytes())?;
            Ok(())
        })
        .unwrap();
    assert!(step.is_some());
}

fn gate(workspace: &WorkspaceFile, id: &str) -> Option<String> {
    workspace
        .get("gate", id)
        .unwrap()
        .map(|value| String::from_utf8(value).unwrap())
}

fn changed(kind: &str, id: &str, effect: Effect) -> Changed {
    Changed {
        kind: kind.to_owned(),
        id: id.to_owned(),
        effect,
    }
}

/// A command with a type of its own, as a feature would write it.
struct MoveGate {
    id: String,
    to: String,
    drag: Option<u32>,
}

impl Command for MoveGate {
    fn kind(&self) -> &str {
        "gate.move"
    }

    fn label(&self) -> String {
        format!("Move gate {}", self.id)
    }

    fn merge_key(&self) -> Option<String> {
        self.drag.map(|drag| format!("gate.move/{}/{drag}", self.id))
    }

    fn detail(&self) -> Option<Vec<u8>> {
        Some(format!("to={}", self.to).into_bytes())
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        if !edit.contains("gate", &self.id)? {
            return Err(format!("there is no gate {}", self.id).into());
        }
        edit.put("gate", &self.id, self.to.as_bytes())?;
        Ok(())
    }
}

fn move_gate(id: &str, to: &str, drag: Option<u32>) -> MoveGate {
    MoveGate {
        id: id.to_owned(),
        to: to.to_owned(),
        drag,
    }
}

#[test]
fn a_new_file_is_empty_and_counts_its_openings() {
    let dir = TempDir::new("new");
    let workspace = open(&dir.file());
    assert_eq!(workspace.session(), 1);
    assert_eq!(workspace.revision(), 0);
    assert_eq!(workspace.count("gate").unwrap(), 0);
    assert!(workspace.history(10).unwrap().is_empty());
    assert!(workspace.next_undo().unwrap().is_none());
    assert!(workspace.next_redo().unwrap().is_none());
    workspace.check().unwrap();
    workspace.close().unwrap();

    let mut workspace = open(&dir.file());
    assert_eq!(workspace.session(), 2);
    assert!(workspace.undo().unwrap().is_none());
    assert!(workspace.redo().unwrap().is_none());
    assert_eq!(workspace.revision(), 0);
}

#[test]
fn a_command_is_undone_and_redone_with_what_changed() {
    let dir = TempDir::new("undo");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "square");
    put(&mut workspace, "2", "circle");

    let step = workspace
        .edit("gate.rework", "Rework gates", |edit| {
            edit.put("gate", "1", b"polygon")?;
            assert!(edit.delete("gate", "2")?);
            assert!(!edit.delete("gate", "9")?);
            edit.put("gate", "3", b"range")?;
            // A command reads what it has written so far.
            assert_eq!(edit.get("gate", "1")?.as_deref(), Some(&b"polygon"[..]));
            assert_eq!(edit.ids("gate")?, ["1", "3"]);
            Ok(())
        })
        .unwrap()
        .unwrap();
    assert_eq!(step.kind, "gate.rework");
    assert_eq!(step.label, "Rework gates");
    assert_eq!(
        step.changes,
        [
            changed("gate", "1", Effect::Updated),
            changed("gate", "2", Effect::Removed),
            changed("gate", "3", Effect::Created),
        ]
    );
    assert_eq!(workspace.revision(), 3);

    let undone = workspace.undo().unwrap().unwrap();
    assert_eq!(undone.seq, step.seq);
    assert_eq!(undone.label, "Rework gates");
    assert_eq!(
        undone.changes,
        [
            changed("gate", "1", Effect::Updated),
            changed("gate", "2", Effect::Created),
            changed("gate", "3", Effect::Removed),
        ]
    );
    assert_eq!(gate(&workspace, "1").as_deref(), Some("square"));
    assert_eq!(gate(&workspace, "2").as_deref(), Some("circle"));
    assert_eq!(gate(&workspace, "3"), None);
    assert_eq!(workspace.next_redo().unwrap().unwrap().label, "Rework gates");
    assert_eq!(workspace.next_undo().unwrap().unwrap().label, "Set gate 2");

    let redone = workspace.redo().unwrap().unwrap();
    assert_eq!(redone.changes, step.changes);
    assert_eq!(gate(&workspace, "1").as_deref(), Some("polygon"));
    assert_eq!(gate(&workspace, "2"), None);
    assert_eq!(gate(&workspace, "3").as_deref(), Some("range"));
    assert!(workspace.redo().unwrap().is_none());
    assert_eq!(workspace.revision(), 5);
    workspace.check().unwrap();
}

#[test]
fn an_empty_value_is_not_a_missing_object() {
    let dir = TempDir::new("empty");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "");
    assert_eq!(workspace.get("gate", "1").unwrap(), Some(Vec::new()));
    assert!(workspace.contains("gate", "1").unwrap());

    workspace
        .edit("gate.delete", "Delete gate", |edit| {
            edit.delete("gate", "1")?;
            Ok(())
        })
        .unwrap()
        .unwrap();
    assert_eq!(workspace.get("gate", "1").unwrap(), None);
    workspace.undo().unwrap().unwrap();
    assert_eq!(workspace.get("gate", "1").unwrap(), Some(Vec::new()));
    workspace.undo().unwrap().unwrap();
    assert_eq!(workspace.get("gate", "1").unwrap(), None);
}

#[test]
fn a_command_that_changes_nothing_leaves_no_step() {
    let dir = TempDir::new("noop");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "square");

    let same_value = workspace.edit("gate.set", "Set gate 1", |edit| {
        edit.put("gate", "1", b"square")?;
        Ok(())
    });
    assert!(same_value.unwrap().is_none());

    let there_and_back = workspace.edit("gate.flicker", "Flicker", |edit| {
        edit.put("gate", "1", b"circle")?;
        edit.put("gate", "2", b"new")?;
        edit.put("gate", "1", b"square")?;
        edit.delete("gate", "2")?;
        Ok(())
    });
    assert!(there_and_back.unwrap().is_none());

    assert!(
        workspace
            .edit("nothing", "Nothing", |_| Ok(()))
            .unwrap()
            .is_none()
    );
    assert_eq!(workspace.history(10).unwrap().len(), 1);
    assert_eq!(workspace.revision(), 1);
}

#[test]
fn a_command_that_fails_changes_nothing() {
    let dir = TempDir::new("fail");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "square");

    let failed = workspace.edit("gate.break", "Break", |edit| {
        edit.put("gate", "1", b"broken")?;
        edit.put("gate", "2", b"broken")?;
        Err("the gate does not fit".into())
    });
    match failed {
        Err(JournalError::Command(reason)) => assert_eq!(reason.to_string(), "the gate does not fit"),
        other => panic!("expected the command's error, got {other:?}"),
    }
    assert_eq!(gate(&workspace, "1").as_deref(), Some("square"));
    assert_eq!(gate(&workspace, "2"), None);
    assert_eq!(workspace.history(10).unwrap().len(), 1);
    assert_eq!(workspace.revision(), 1);

    // The journal's own errors come back as themselves, not as the command's.
    let invalid = workspace.edit("gate.set", "Set", |edit| {
        edit.put("gate", "1", b"changed")?;
        edit.put("", "1", b"no kind")?;
        Ok(())
    });
    assert!(matches!(invalid, Err(JournalError::Invalid(_))), "{invalid:?}");
    assert_eq!(gate(&workspace, "1").as_deref(), Some("square"));
    assert!(matches!(
        workspace.edit("", "No kind", |_| Ok(())),
        Err(JournalError::Invalid(_))
    ));

    let missing = workspace.execute(&move_gate("7", "anywhere", None));
    assert!(matches!(missing, Err(JournalError::Command(_))), "{missing:?}");

    // A panic inside a command is rolled back like an error.
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = workspace.edit("gate.panic", "Panic", |edit| {
            edit.put("gate", "1", b"half done")?;
            panic!("a bug in a command");
        });
    }));
    assert!(panicked.is_err());
    assert_eq!(gate(&workspace, "1").as_deref(), Some("square"));
    put(&mut workspace, "1", "still works");
    workspace.check().unwrap();
}

#[test]
fn a_new_edit_after_an_undo_ends_the_redo() {
    let dir = TempDir::new("branch");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "a");
    put(&mut workspace, "1", "b");
    put(&mut workspace, "1", "c");
    workspace.undo().unwrap().unwrap();
    workspace.undo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1").as_deref(), Some("a"));
    let undone: Vec<bool> = workspace.history(10).unwrap().iter().map(|e| e.undone).collect();
    assert_eq!(undone, [true, true, false]);

    put(&mut workspace, "1", "d");
    assert!(workspace.redo().unwrap().is_none());
    let history = workspace.history(10).unwrap();
    assert_eq!(history.len(), 2);
    // Entry numbers are never reused, so the new step is not mistaken for
    // one of the two that were dropped.
    assert_eq!(history[0].seq, 4);
    assert_eq!(history[1].seq, 1);
    workspace.undo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1").as_deref(), Some("a"));
    workspace.check().unwrap();
}

#[test]
fn the_undo_history_is_still_there_after_reopening() {
    let dir = TempDir::new("reopen");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "a");
    put(&mut workspace, "1", "b");
    put(&mut workspace, "2", "c");
    workspace.undo().unwrap().unwrap();
    // Dropped without closing, as when the app is killed.
    drop(workspace);

    let mut workspace = open(&dir.file());
    assert_eq!(workspace.revision(), 4);
    assert_eq!(gate(&workspace, "1").as_deref(), Some("b"));
    assert_eq!(gate(&workspace, "2"), None);
    workspace.redo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "2").as_deref(), Some("c"));
    workspace.undo().unwrap().unwrap();
    workspace.undo().unwrap().unwrap();
    workspace.undo().unwrap().unwrap();
    assert!(workspace.undo().unwrap().is_none());
    assert_eq!(workspace.count("gate").unwrap(), 0);
    let sessions: Vec<u64> = workspace.history(10).unwrap().iter().map(|e| e.session).collect();
    assert_eq!(sessions, [1, 1, 1]);
}

#[test]
fn the_commands_of_a_job_are_one_step() {
    let dir = TempDir::new("job");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "x=0");
    let job = |key: &str| {
        Some(Job {
            key: key.to_owned(),
            label: "Gate the plate".to_owned(),
        })
    };

    // Three different commands of one job: one step under the job's label.
    workspace.set_job(job("a"));
    put(&mut workspace, "2", "y=0");
    workspace.execute(&move_gate("1", "x=1", None)).unwrap().unwrap();
    let last = workspace
        .execute(&move_gate("2", "y=1", Some(7)))
        .unwrap()
        .unwrap();
    assert_eq!(last.label, "Gate the plate");
    let history = workspace.history(10).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].label, "Gate the plate");

    // A command outside the job is its own step, and the job's next command
    // starts a new one.
    workspace.set_job(None);
    workspace.execute(&move_gate("1", "x=2", None)).unwrap().unwrap();
    workspace.set_job(job("a"));
    workspace.execute(&move_gate("1", "x=3", None)).unwrap().unwrap();
    // Another job does not join this one.
    workspace.set_job(job("b"));
    workspace.execute(&move_gate("1", "x=4", None)).unwrap().unwrap();
    workspace.set_job(None);
    assert_eq!(workspace.history(10).unwrap().len(), 5);

    for _ in 0..3 {
        workspace.undo().unwrap().unwrap();
    }
    assert_eq!(gate(&workspace, "1").as_deref(), Some("x=1"));
    assert_eq!(gate(&workspace, "2").as_deref(), Some("y=1"));
    // One undo takes back the whole first job, and one redo brings it back.
    workspace.undo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1").as_deref(), Some("x=0"));
    assert_eq!(gate(&workspace, "2"), None);
    workspace.redo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1").as_deref(), Some("x=1"));
    assert_eq!(gate(&workspace, "2").as_deref(), Some("y=1"));
}

#[test]
fn commands_with_the_same_merge_key_are_one_step() {
    let dir = TempDir::new("merge");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "x=0");
    put(&mut workspace, "2", "y=0");

    // One drag of gate 1, reported three times.
    let first = workspace
        .execute(&move_gate("1", "x=1", Some(1)))
        .unwrap()
        .unwrap();
    let second = workspace
        .execute(&move_gate("1", "x=2", Some(1)))
        .unwrap()
        .unwrap();
    let third = workspace
        .execute(&move_gate("1", "x=3", Some(1)))
        .unwrap()
        .unwrap();
    assert_eq!(first.seq, second.seq);
    assert_eq!(first.seq, third.seq);
    assert_eq!(workspace.history(10).unwrap().len(), 3);
    assert_eq!(workspace.revision(), 5);

    // A second drag, and a drag of another gate, are steps of their own.
    workspace
        .execute(&move_gate("1", "x=4", Some(2)))
        .unwrap()
        .unwrap();
    workspace
        .execute(&move_gate("2", "y=1", Some(2)))
        .unwrap()
        .unwrap();
    // No key: never merged.
    workspace.execute(&move_gate("2", "y=2", None)).unwrap().unwrap();
    workspace.execute(&move_gate("2", "y=3", None)).unwrap().unwrap();
    let newest = &workspace.history(10).unwrap()[0];
    assert_eq!(newest.detail.as_deref(), Some(&b"to=y=3"[..]));
    assert_eq!(workspace.history(10).unwrap().len(), 7);

    for expected in [
        ("x=4", "y=2"),
        ("x=4", "y=1"),
        ("x=4", "y=0"),
        ("x=3", "y=0"),
        ("x=0", "y=0"),
    ] {
        workspace.undo().unwrap().unwrap();
        assert_eq!(gate(&workspace, "1").as_deref(), Some(expected.0));
        assert_eq!(gate(&workspace, "2").as_deref(), Some(expected.1));
    }
    // The whole first drag comes back as one step.
    workspace.redo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1").as_deref(), Some("x=3"));

    // An undo or a redo in between ends the merging.
    workspace
        .execute(&move_gate("1", "x=5", Some(1)))
        .unwrap()
        .unwrap();
    assert_eq!(workspace.history(10).unwrap().len(), 4);
    workspace.undo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1").as_deref(), Some("x=3"));
    workspace.check().unwrap();
}

#[test]
fn a_merged_step_that_cancels_out_is_dropped() {
    let dir = TempDir::new("cancel");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "x=0");
    workspace
        .execute(&move_gate("1", "x=1", Some(1)))
        .unwrap()
        .unwrap();
    // Dragged back to where it started.
    let back = workspace
        .execute(&move_gate("1", "x=0", Some(1)))
        .unwrap()
        .unwrap();
    assert_eq!(back.changes, [changed("gate", "1", Effect::Updated)]);
    assert_eq!(gate(&workspace, "1").as_deref(), Some("x=0"));
    assert_eq!(workspace.history(10).unwrap().len(), 1);
    assert_eq!(workspace.next_undo().unwrap().unwrap().label, "Set gate 1");
    // The next move with the same key starts a fresh step.
    workspace
        .execute(&move_gate("1", "x=2", Some(1)))
        .unwrap()
        .unwrap();
    assert_eq!(workspace.history(10).unwrap().len(), 2);
    workspace.undo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1").as_deref(), Some("x=0"));
    workspace.check().unwrap();
}

#[test]
fn the_history_keeps_only_the_newest_steps() {
    let dir = TempDir::new("limit");
    let mut options = options();
    options.history_limit = Some(3);
    let mut workspace = WorkspaceFile::open_with(dir.file(), options).unwrap();
    for value in ["a", "b", "c", "d", "e"] {
        put(&mut workspace, "1", value);
    }
    assert_eq!(workspace.history(10).unwrap().len(), 3);
    for expected in ["d", "c", "b"] {
        workspace.undo().unwrap().unwrap();
        assert_eq!(gate(&workspace, "1").as_deref(), Some(expected));
    }
    assert!(workspace.undo().unwrap().is_none());
    // Steps that are undone do not count against the limit.
    workspace.redo().unwrap().unwrap();
    workspace.redo().unwrap().unwrap();
    workspace.redo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1").as_deref(), Some("e"));
    workspace.check().unwrap();
}

#[test]
fn the_history_stays_under_its_byte_cap_and_keeps_the_newest_step() {
    let dir = TempDir::new("bytes");
    let mut options = options();
    options.history_limit = None;
    options.history_bytes = Some(10_000);
    let mut workspace = WorkspaceFile::open_with(dir.file(), options).unwrap();
    // Each step records about 2,000 bytes: the old value and the new one.
    for round in 0..20 {
        put(&mut workspace, "1", &format!("{round:>1000}"));
    }
    let kept = workspace.history(100).unwrap().len();
    assert!((4..=5).contains(&kept), "kept {kept} steps");

    // One step larger than the whole cap is still kept, and can be undone.
    let large = "L".repeat(50_000);
    put(&mut workspace, "1", &large);
    assert_eq!(workspace.history(100).unwrap().len(), 1);
    workspace.undo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1").unwrap().trim(), "19");
    assert!(workspace.undo().unwrap().is_none());
    workspace.check().unwrap();
}

#[test]
fn new_ids_are_never_reused() {
    let dir = TempDir::new("ids");
    let mut workspace = open(&dir.file());
    let make = |workspace: &mut WorkspaceFile| {
        let mut made = 0;
        workspace
            .edit("gate.create", "Create gate", |edit| {
                made = edit.new_id();
                edit.put("gate", &made.to_string(), b"new")?;
                Ok(())
            })
            .unwrap()
            .unwrap();
        made
    };
    assert_eq!(make(&mut workspace), 1);
    assert_eq!(make(&mut workspace), 2);
    workspace.undo().unwrap().unwrap();
    // Gate 2 is undone, and its number is still spoken for.
    assert_eq!(make(&mut workspace), 3);
    drop(workspace);
    let mut workspace = open(&dir.file());
    assert_eq!(make(&mut workspace), 4);
    assert_eq!(workspace.ids("gate").unwrap(), ["1", "3", "4"]);
}

#[test]
fn a_second_handle_is_told_when_the_file_changed_under_it() {
    let dir = TempDir::new("stale");
    let mut first = open(&dir.file());
    let mut second = open(&dir.file());
    put(&mut first, "1", "from the first");

    let stale = second.edit("gate.set", "Set", |edit| {
        edit.put("gate", "1", b"from the second")?;
        Ok(())
    });
    assert!(
        matches!(
            stale,
            Err(JournalError::ChangedElsewhere {
                expected: 0,
                found: 1
            })
        ),
        "{stale:?}"
    );
    assert!(matches!(
        second.undo(),
        Err(JournalError::ChangedElsewhere { .. })
    ));
    assert_eq!(gate(&second, "1").as_deref(), Some("from the first"));

    assert_eq!(second.refresh().unwrap(), 1);
    put(&mut second, "1", "from the second");
    assert!(matches!(first.redo(), Err(JournalError::ChangedElsewhere { .. })));
    first.refresh().unwrap();
    first.undo().unwrap().unwrap();
    assert_eq!(gate(&first, "1").as_deref(), Some("from the first"));
}

#[test]
fn a_file_that_is_not_a_workspace_is_refused_and_left_alone() {
    let dir = TempDir::new("foreign");

    let text = dir.0.join("notes.txt");
    let words = "These are my notes, and they are longer than a database header would be. ".repeat(4);
    fs::write(&text, &words).unwrap();
    let refused = WorkspaceFile::open(&text);
    assert!(
        matches!(refused, Err(JournalError::NotAWorkspace(_))),
        "{refused:?}"
    );
    assert_eq!(fs::read_to_string(&text).unwrap(), words);

    // Another program's SQLite database.
    let other = dir.0.join("other.db");
    let conn = rusqlite::Connection::open(&other).unwrap();
    conn.execute_batch("CREATE TABLE theirs (x); INSERT INTO theirs VALUES (1);")
        .unwrap();
    drop(conn);
    let before = fs::read(&other).unwrap();
    let refused = WorkspaceFile::open(&other);
    assert!(
        matches!(refused, Err(JournalError::NotAWorkspace(_))),
        "{refused:?}"
    );
    assert_eq!(fs::read(&other).unwrap(), before);

    // A workspace from a newer FlowGo.
    let newer = dir.file();
    open(&newer).close().unwrap();
    let conn = rusqlite::Connection::open(&newer).unwrap();
    conn.pragma_update(None, "user_version", 99).unwrap();
    drop(conn);
    let refused = WorkspaceFile::open(&newer);
    assert!(
        matches!(
            refused,
            Err(JournalError::NewerFormat {
                found: 99,
                supported: 1,
                ..
            })
        ),
        "{refused:?}"
    );
}

#[test]
fn an_object_changed_behind_the_journal_stops_the_undo() {
    let dir = TempDir::new("diverged");
    let mut workspace = open(&dir.file());
    put(&mut workspace, "1", "a");
    put(&mut workspace, "2", "b");
    put(&mut workspace, "1", "c");

    let conn = rusqlite::Connection::open(dir.file()).unwrap();
    conn.execute("UPDATE object SET value = x'00' WHERE id = '1'", [])
        .unwrap();
    drop(conn);

    let refused = workspace.undo();
    assert!(
        matches!(&refused, Err(JournalError::Diverged { seq: 3, kind, id }) if kind == "gate" && id == "1"),
        "{refused:?}"
    );
    // Nothing moved: the step is still there to undo once the object is right.
    assert_eq!(workspace.next_undo().unwrap().unwrap().seq, 3);
    assert_eq!(workspace.get("gate", "1").unwrap(), Some(vec![0]));
    assert_eq!(gate(&workspace, "2").as_deref(), Some("b"));
}

#[test]
fn one_command_can_change_thousands_of_objects() {
    let dir = TempDir::new("bulk");
    let mut workspace = open(&dir.file());
    let step = workspace
        .edit("group.apply", "Apply gates to group", |edit| {
            for sample in 0..5_000 {
                edit.put(
                    "gate",
                    &format!("{sample:05}"),
                    format!("gate of sample {sample}").as_bytes(),
                )?;
            }
            Ok(())
        })
        .unwrap()
        .unwrap();
    assert_eq!(step.changes.len(), 5_000);
    assert_eq!(workspace.count("gate").unwrap(), 5_000);
    assert_eq!(workspace.history(10).unwrap().len(), 1);

    let mut seen = 0;
    workspace
        .for_each("gate", |id, value| {
            assert_eq!(
                value,
                format!("gate of sample {}", id.parse::<u32>().unwrap()).as_bytes()
            );
            seen += 1;
        })
        .unwrap();
    assert_eq!(seen, 5_000);

    assert_eq!(workspace.undo().unwrap().unwrap().changes.len(), 5_000);
    assert_eq!(workspace.count("gate").unwrap(), 0);
    workspace.redo().unwrap().unwrap();
    assert_eq!(workspace.count("gate").unwrap(), 5_000);
    workspace.check().unwrap();
}

#[test]
fn closing_leaves_one_complete_file() {
    let dir = TempDir::new("close");
    let path = dir.file();
    let mut workspace = open(&path);
    put(&mut workspace, "1", "kept");
    let side = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    assert!(side("-wal").exists());
    workspace.close().unwrap();
    let left_over = fs::metadata(side("-wal")).map_or(0, |wal| wal.len());
    assert_eq!(left_over, 0, "the write-ahead file should be folded in");

    // The main file alone is the whole workspace.
    let moved = dir.0.join("moved.flowgo");
    fs::copy(&path, &moved).unwrap();
    let mut workspace = open(&moved);
    assert_eq!(gate(&workspace, "1").as_deref(), Some("kept"));
    workspace.undo().unwrap().unwrap();
    assert_eq!(gate(&workspace, "1"), None);
}

#[test]
fn the_handle_can_move_to_another_thread() {
    fn assert_send<T: Send>() {}
    assert_send::<WorkspaceFile>();
}
