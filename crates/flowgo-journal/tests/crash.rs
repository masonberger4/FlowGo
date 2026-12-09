//! The journal against a model of what it should hold: over long random
//! runs of edits, undos and redos, after the writing process is killed, and
//! after the write-ahead file is cut short at every length.
//!
//! Every step of a run is decided by the seed, the step number and the
//! model alone, and every step moves the file's revision by exactly one. So
//! a file found at revision `n` must hold exactly what the model holds after
//! `n` steps, however the file got there.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use flowgo_journal::{Command, CommandError, Durability, Edit, Options, WorkspaceFile};

/// A folder that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flowgo-journal-crash-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A small repeatable random number generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn new(seed: u64, step: u64) -> Rng {
        let mut rng = Rng((seed ^ step.wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1);
        rng.next();
        rng.next();
        rng
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

type Key = (String, String);
type Image = Option<Vec<u8>>;
type Changes = BTreeMap<Key, (Image, Image)>;

const KINDS: [&str; 3] = ["gate", "matrix", "sample"];

enum Op {
    Put(Key, Vec<u8>),
    Delete(Key),
}

enum Action {
    Edit { merge_key: Option<String>, ops: Vec<Op> },
    Undo,
    Redo,
}

/// What the workspace file should hold: the objects and both stacks.
struct Model {
    limit: Option<usize>,
    state: BTreeMap<Key, Vec<u8>>,
    undo: Vec<Changes>,
    redo: Vec<Changes>,
    /// The merge key of the newest step, when the next edit may join it.
    merge: Option<String>,
}

impl Model {
    fn new(limit: Option<usize>) -> Model {
        Model {
            limit,
            state: BTreeMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            merge: None,
        }
    }

    /// The step a run takes at `step`. It always changes something.
    fn next_action(&self, seed: u64, step: u64) -> Action {
        let mut rng = Rng::new(seed, step);
        let roll = rng.below(100);
        if roll < 22 && !self.undo.is_empty() {
            return Action::Undo;
        }
        if roll < 40 && !self.redo.is_empty() {
            return Action::Redo;
        }
        let merge_key = match rng.below(4) {
            0 => Some("nudge-a".to_owned()),
            1 => Some("nudge-b".to_owned()),
            _ => None,
        };
        let key = |rng: &mut Rng| {
            let kind = KINDS[rng.below(3) as usize];
            (kind.to_owned(), rng.below(6).to_string())
        };
        let mut ops = Vec::new();
        for _ in 0..rng.below(4) {
            let target = key(&mut rng);
            ops.push(match rng.below(6) {
                0 | 1 => Op::Delete(target),
                // Few distinct values, so writing what is already there and
                // nudging back to an earlier value both happen.
                2 | 3 => Op::Put(target, format!("v{}", rng.below(3)).into_bytes()),
                4 => Op::Put(target, Vec::new()),
                // Larger than a database page.
                _ => Op::Put(target, vec![b'x'; 3000 + rng.below(6000) as usize]),
            });
        }
        // The last write is new every time, so the step never cancels out.
        ops.push(Op::Put(key(&mut rng), format!("step {step}").into_bytes()));
        Action::Edit { merge_key, ops }
    }

    fn apply(&mut self, action: &Action) {
        match action {
            Action::Undo => {
                let step = self.undo.pop().unwrap();
                for (key, (before, _)) in &step {
                    set(&mut self.state, key, before);
                }
                self.redo.push(step);
                self.merge = None;
            }
            Action::Redo => {
                let step = self.redo.pop().unwrap();
                for (key, (_, after)) in &step {
                    set(&mut self.state, key, after);
                }
                self.undo.push(step);
                self.merge = None;
            }
            Action::Edit { merge_key, ops } => {
                let mut first_seen: BTreeMap<Key, Image> = BTreeMap::new();
                for op in ops {
                    let (Op::Put(key, _) | Op::Delete(key)) = op;
                    first_seen
                        .entry(key.clone())
                        .or_insert_with(|| self.state.get(key).cloned());
                    match op {
                        Op::Put(key, value) => self.state.insert(key.clone(), value.clone()),
                        Op::Delete(key) => self.state.remove(key),
                    };
                }
                let net: Changes = first_seen
                    .into_iter()
                    .filter_map(|(key, before)| {
                        let after = self.state.get(&key).cloned();
                        (before != after).then_some((key, (before, after)))
                    })
                    .collect();
                assert!(!net.is_empty(), "a scripted edit must change something");
                self.redo.clear();
                if merge_key.is_some() && *merge_key == self.merge {
                    let newest = self.undo.last_mut().unwrap();
                    for (key, (before, after)) in net {
                        match newest.get_mut(&key) {
                            Some(earlier) if earlier.0 == after => {
                                newest.remove(&key);
                            }
                            Some(earlier) => earlier.1 = after,
                            None => {
                                newest.insert(key, (before, after));
                            }
                        }
                    }
                    if newest.is_empty() {
                        self.undo.pop();
                        self.merge = None;
                    }
                } else {
                    self.undo.push(net);
                    self.merge.clone_from(merge_key);
                }
                if let Some(limit) = self.limit {
                    while self.undo.len() > limit {
                        self.undo.remove(0);
                    }
                    if self.undo.is_empty() {
                        self.merge = None;
                    }
                }
            }
        }
    }

    /// The model after `steps` steps. `reopened` lists the step numbers at
    /// which the file was opened again, which ends merging.
    fn replay(seed: u64, steps: u64, reopened: &[u64], limit: Option<usize>) -> Model {
        let mut model = Model::new(limit);
        for step in 0..steps {
            if reopened.contains(&step) {
                model.merge = None;
            }
            let action = model.next_action(seed, step);
            model.apply(&action);
        }
        model.merge = None;
        model
    }
}

fn set(state: &mut BTreeMap<Key, Vec<u8>>, key: &Key, image: &Image) {
    match image {
        Some(value) => state.insert(key.clone(), value.clone()),
        None => state.remove(key),
    };
}

/// A scripted edit as a command.
struct Scripted<'a> {
    step: u64,
    merge_key: &'a Option<String>,
    ops: &'a [Op],
}

impl Command for Scripted<'_> {
    fn kind(&self) -> &str {
        "test.scripted"
    }

    fn label(&self) -> String {
        format!("Step {}", self.step)
    }

    fn merge_key(&self) -> Option<String> {
        self.merge_key.clone()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        for op in self.ops {
            match op {
                Op::Put((kind, id), value) => edit.put(kind, id, value)?,
                Op::Delete((kind, id)) => {
                    edit.delete(kind, id)?;
                }
            }
        }
        Ok(())
    }
}

fn apply_to_file(workspace: &mut WorkspaceFile, action: &Action, step: u64) {
    let done = match action {
        Action::Undo => workspace.undo().unwrap(),
        Action::Redo => workspace.redo().unwrap(),
        Action::Edit { merge_key, ops } => workspace.execute(&Scripted { step, merge_key, ops }).unwrap(),
    };
    assert!(done.is_some(), "step {step} changed nothing");
    assert_eq!(workspace.revision(), step + 1);
}

fn assert_same(workspace: &WorkspaceFile, model: &Model, context: &str) {
    let mut stored = BTreeMap::new();
    for kind in KINDS {
        workspace
            .for_each(kind, |id, value| {
                stored.insert((kind.to_owned(), id.to_owned()), value.to_vec());
            })
            .unwrap();
    }
    assert!(
        stored == model.state,
        "{context}: the objects differ from the model"
    );
    let history = workspace.history(usize::MAX).unwrap();
    let undone = history.iter().filter(|entry| entry.undone).count();
    assert_eq!(
        history.len() - undone,
        model.undo.len(),
        "{context}: steps of undo"
    );
    assert_eq!(undone, model.redo.len(), "{context}: steps of redo");
}

/// Undoes everything, then redoes everything, checking against the model
/// after each.
fn assert_round_trip(workspace: &mut WorkspaceFile, model: &mut Model, context: &str) {
    while !model.undo.is_empty() {
        model.apply(&Action::Undo);
        assert!(
            workspace.undo().unwrap().is_some(),
            "{context}: undo ran out early"
        );
    }
    assert!(
        workspace.undo().unwrap().is_none(),
        "{context}: undo went too far"
    );
    assert_same(workspace, model, context);
    while !model.redo.is_empty() {
        model.apply(&Action::Redo);
        assert!(
            workspace.redo().unwrap().is_some(),
            "{context}: redo ran out early"
        );
    }
    assert!(
        workspace.redo().unwrap().is_none(),
        "{context}: redo went too far"
    );
    assert_same(workspace, model, context);
}

fn fast(limit: Option<usize>) -> Options {
    let mut options = Options::default();
    options.durability = Durability::ProcessKill;
    options.history_limit = limit.map(|limit| limit as u64);
    options
}

#[test]
fn random_edits_undos_and_redos_match_the_model() {
    let runs: [(u64, Option<usize>); 6] = [
        (1, None),
        (2, Some(0)),
        (3, Some(1)),
        (4, Some(3)),
        (5, Some(40)),
        (6, None),
    ];
    for (seed, limit) in runs {
        let dir = TempDir::new("model");
        let path = dir.join("run.flowgo");
        let mut workspace = WorkspaceFile::open_with(&path, fast(limit)).unwrap();
        let mut model = Model::new(limit);
        let mut rng = Rng::new(seed, u64::MAX);
        for step in 0..400 {
            if rng.below(40) == 0 {
                drop(workspace);
                workspace = WorkspaceFile::open_with(&path, fast(limit)).unwrap();
                model.merge = None;
            }
            let action = model.next_action(seed, step);
            apply_to_file(&mut workspace, &action, step);
            model.apply(&action);
            assert_same(&workspace, &model, &format!("seed {seed}, step {step}"));
        }
        workspace.check().unwrap();
        assert_round_trip(&mut workspace, &mut model, &format!("seed {seed}"));
        workspace.check().unwrap();
        workspace.close().unwrap();
    }
}

fn side_file(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// A power cut can leave any leading part of the write-ahead file on disk.
/// Whatever the length, the file must open to the objects and the history of
/// some whole number of steps, and a longer file never to fewer steps.
#[test]
fn every_length_of_the_write_ahead_file_opens_to_whole_steps() {
    const SEED: u64 = 77;
    const STEPS: u64 = 40;
    let dir = TempDir::new("cut");
    let path = dir.join("live.flowgo");
    let mut workspace = WorkspaceFile::open_with(&path, fast(None)).unwrap();
    let mut model = Model::new(None);
    for step in 0..STEPS {
        let action = model.next_action(SEED, step);
        apply_to_file(&mut workspace, &action, step);
        model.apply(&action);
    }

    // Taken while the file is open, so nothing has been folded into the main
    // file and every step is in the write-ahead file.
    let main = fs::read(&path).unwrap();
    let wal = fs::read(side_file(&path, "-wal")).unwrap();
    drop(workspace);
    let page = u32::from_be_bytes([wal[8], wal[9], wal[10], wal[11]]) as usize;
    let frame = 24 + page;
    assert!(
        wal.len() > 32 + 40 * frame,
        "the steps should all be in the write-ahead file"
    );

    // Around every frame boundary, and inside every frame.
    let mut cuts = vec![0, 1, 31, 32];
    let mut rng = Rng::new(SEED, u64::MAX);
    let mut boundary = 32 + frame;
    while boundary <= wal.len() {
        cuts.extend([boundary - 1, boundary]);
        cuts.push(boundary - 1 - rng.below(frame as u64 - 1) as usize);
        boundary += frame;
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut last_revision = 0;
    for (index, cut) in cuts.iter().enumerate() {
        let copy = dir.join(&format!("cut-{index}.flowgo"));
        fs::write(&copy, &main).unwrap();
        fs::write(side_file(&copy, "-wal"), &wal[..*cut]).unwrap();

        let mut reopened = WorkspaceFile::open_with(&copy, fast(None)).unwrap();
        let revision = reopened.revision();
        let context = format!("write-ahead file cut at {cut} of {}", wal.len());
        assert!(
            revision >= last_revision,
            "{context}: went back to step {revision}"
        );
        assert!(revision <= STEPS, "{context}");
        last_revision = revision;
        let mut expected = Model::replay(SEED, revision, &[], None);
        assert_same(&reopened, &expected, &context);
        reopened.check().unwrap();
        // The recovered file still works as a workspace.
        if index % 16 == 0 {
            assert_round_trip(&mut reopened, &mut expected, &context);
        }
        drop(reopened);
        let _ = fs::remove_file(&copy);
    }
    assert_eq!(
        last_revision, STEPS,
        "the whole write-ahead file holds every step"
    );
}

const CHILD_ENV: &str = "FLOWGO_JOURNAL_CRASH_CHILD";
const KILL_SEED: u64 = 2192;
const KILL_LIMIT: Option<usize> = Some(25);

fn kill_options() -> Options {
    // The default durability, as the app uses it.
    let mut options = Options::default();
    options.history_limit = KILL_LIMIT.map(|limit| limit as u64);
    options
}

fn read_numbers(path: &Path) -> Vec<u64> {
    let text = fs::read_to_string(path).unwrap_or_default();
    // Only whole lines count: the writer may have been killed inside one.
    let whole = text.rfind('\n').map_or("", |end| &text[..end]);
    whole.lines().filter_map(|line| line.parse().ok()).collect()
}

/// The process that gets killed. It does nothing in an ordinary test run.
/// Started by `kill_and_reopen_loses_nothing` with the folder to work in, it
/// edits the workspace there without stopping and notes each step in a file
/// once the step has returned.
#[test]
fn child_writer() {
    let Ok(dir) = std::env::var(CHILD_ENV) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let reopened = read_numbers(&dir.join("reopened"));
    let mut workspace = WorkspaceFile::open_with(dir.join("killed.flowgo"), kill_options()).unwrap();
    let mut model = Model::replay(KILL_SEED, workspace.revision(), &reopened, KILL_LIMIT);
    let mut returned = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("returned"))
        .unwrap();
    let started = Instant::now();
    // The time limit only matters if the parent dies first.
    while started.elapsed() < Duration::from_secs(60) {
        let step = workspace.revision();
        let action = model.next_action(KILL_SEED, step);
        apply_to_file(&mut workspace, &action, step);
        model.apply(&action);
        returned
            .write_all(format!("{}\n", workspace.revision()).as_bytes())
            .unwrap();
    }
}

/// Kills a process that is editing a workspace, at a random moment, again and
/// again. After every kill the file must hold every step that had returned,
/// at most the one step that was in flight on top, and nothing partial.
#[test]
fn kill_and_reopen_loses_nothing() {
    const ROUNDS: u64 = 12;
    let dir = TempDir::new("kill");
    let path = dir.join("killed.flowgo");
    let returned_path = dir.join("returned");
    let test_binary = std::env::current_exe().unwrap();
    let mut rng = Rng::new(KILL_SEED, u64::MAX);
    let mut reopened: Vec<u64> = Vec::new();
    let mut revision = 0;

    for round in 0..ROUNDS {
        reopened.push(revision);
        let lines: String = reopened.iter().map(|step| format!("{step}\n")).collect();
        fs::write(dir.join("reopened"), lines).unwrap();
        let _ = fs::remove_file(&returned_path);

        let mut child = Process::new(&test_binary)
            .args(["child_writer", "--exact", "--nocapture", "--test-threads", "1"])
            .env(CHILD_ENV, &dir.0)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();

        // Let it get some steps in, then kill it while it is writing.
        let wanted = 1 + rng.below(25) as usize;
        let deadline = Instant::now() + Duration::from_secs(60);
        while read_numbers(&returned_path).len() < wanted {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("round {round}: the writer stopped by itself ({status})");
            }
            assert!(
                Instant::now() < deadline,
                "round {round}: the writer made no progress"
            );
            thread::sleep(Duration::from_millis(1));
        }
        thread::sleep(Duration::from_micros(rng.below(4000)));
        child.kill().unwrap();
        child.wait().unwrap();

        let returned = read_numbers(&returned_path).last().copied().unwrap_or(revision);
        let workspace = WorkspaceFile::open_with(&path, kill_options()).unwrap();
        let found = workspace.revision();
        assert!(
            found >= returned,
            "round {round}: step {returned} had returned and the file is back at step {found}"
        );
        assert!(
            found <= returned + 1,
            "round {round}: the file is at step {found}, past the step in flight after {returned}"
        );
        let model = Model::replay(KILL_SEED, found, &reopened, KILL_LIMIT);
        assert_same(
            &workspace,
            &model,
            &format!("round {round}, killed at step {found}"),
        );
        workspace.check().unwrap();
        workspace.close().unwrap();
        assert!(found > revision, "round {round}: no step survived");
        revision = found;
    }

    let mut workspace = WorkspaceFile::open_with(&path, kill_options()).unwrap();
    let mut model = Model::replay(KILL_SEED, revision, &reopened, KILL_LIMIT);
    assert_round_trip(&mut workspace, &mut model, "after the last kill");
    workspace.check().unwrap();
}
