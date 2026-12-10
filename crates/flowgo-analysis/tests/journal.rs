//! Gates, scales and matrices in the workspace file: every object reads
//! back as written, damaged bytes are errors, and every command undoes and
//! redoes with the model following the file.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_analysis::{
    AddChain, AddPopulation, AnalysisError, AssignMatrix, Batch, Changes, CopyTree, MATRIX_KIND, MatrixId,
    Model, NamedRule, POPULATION_KIND, PutMatrix, RemoveMatrix, RemovePopulation, RemoveTree,
    RenamePopulation, SAMPLE_MATRIX_KIND, SCALE_KIND, SetRule, SetScale, StoredPopulation, Unresolved,
    assignment_from_bytes, assignment_to_bytes, check_tree_key, created_matrices, created_populations,
    matrix_from_bytes, matrix_to_bytes, parse_population_key, parse_scale_key, population_key, scale_key,
};
use flowgo_comp::{Output, SpilloverMatrix};
use flowgo_gate::{BiexSettings, Columns, Gate, Interval, PopulationId, Rule, Scale};
use flowgo_journal::{Command, Durability, JournalError, Options, Step, WorkspaceFile};

const KINDS: [&str; 4] = [POPULATION_KIND, SCALE_KIND, MATRIX_KIND, SAMPLE_MATRIX_KIND];

/// A folder that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flowgo-analysis-test-{name}-{}-{}",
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

/// Every object of this crate's kinds, by kind and id.
type Snapshot = BTreeMap<(String, String), Vec<u8>>;

/// A workspace file and a model that follows it. Every step is checked:
/// the model must equal one loaded afresh from the file.
struct Workspace {
    file: WorkspaceFile,
    model: Model,
    // Last, so that the file is closed before its folder is removed.
    dir: TempDir,
}

impl Workspace {
    fn new(name: &str) -> Workspace {
        let dir = TempDir::new(name);
        let file = WorkspaceFile::open_with(dir.file(), options()).unwrap();
        let model = Model::load(&file).unwrap();
        Workspace { file, model, dir }
    }

    fn snapshot(&self) -> Snapshot {
        let mut all = Snapshot::new();
        for kind in KINDS {
            self.file
                .for_each(kind, |id, bytes| {
                    all.insert((kind.to_owned(), id.to_owned()), bytes.to_vec());
                })
                .unwrap();
        }
        all
    }

    fn follow(&mut self, step: &Step) -> Changes {
        let changes = self.model.apply(&self.file, step).unwrap();
        assert_eq!(
            self.model,
            Model::load(&self.file).unwrap(),
            "after {}",
            step.label
        );
        changes
    }

    fn run(&mut self, command: &dyn Command) -> (Step, Changes) {
        let step = self
            .file
            .execute(command)
            .unwrap()
            .expect("the command changes something");
        let changes = self.follow(&step);
        (step, changes)
    }

    /// Runs a command that must be refused and must leave the file as it
    /// was. Returns the reason.
    fn refused(&mut self, command: &dyn Command) -> String {
        let before = self.snapshot();
        let error = self.file.execute(command).expect_err("the command is refused");
        assert!(matches!(error, JournalError::Command(_)), "{error}");
        assert_eq!(self.snapshot(), before);
        error.to_string()
    }

    fn undo(&mut self) -> Changes {
        let step = self.file.undo().unwrap().expect("a step to undo");
        self.follow(&step)
    }

    fn redo(&mut self) -> Changes {
        let step = self.file.redo().unwrap().expect("a step to redo");
        self.follow(&step)
    }

    fn add(&mut self, tree: &str, name: &str, parent: Option<PopulationId>, rule: NamedRule) -> PopulationId {
        let (step, changes) = self.run(&AddPopulation {
            tree: tree.into(),
            name: name.into(),
            parent,
            rule,
        });
        assert_eq!(changes.trees, [tree]);
        let created = created_populations(&step);
        assert_eq!(created.len(), 1);
        assert_eq!(created[0].0, tree);
        created[0].1
    }

    fn put_matrix(&mut self, matrix: SpilloverMatrix) -> MatrixId {
        let (step, _) = self.run(&PutMatrix { id: None, matrix });
        let created = created_matrices(&step);
        assert_eq!(created.len(), 1);
        created[0]
    }

    fn set_scale(&mut self, tree: &str, parameter: &str, scale: Scale) {
        self.run(&SetScale {
            tree: tree.into(),
            parameter: parameter.into(),
            scale: Some(scale),
            nudge: false,
        });
    }

    /// The ids and names of a tree's stored populations.
    fn names_of(&self, tree: &str) -> Vec<(PopulationId, String)> {
        self.model
            .tree(tree)
            .into_iter()
            .flat_map(|def| def.populations())
            .map(|(id, population)| (id, population.name.clone()))
            .collect()
    }
}

/// The parameters of the samples in these tests.
fn names() -> Vec<String> {
    ["FSC-A", "SSC-A", "B530-A", "Comp-B530-A", "Time"]
        .map(String::from)
        .to_vec()
}

fn square(low: f64, high: f64) -> Vec<[f64; 2]> {
    vec![[low, low], [high, low], [high, high], [low, high]]
}

/// A square gate on two of [`names`].
fn gate(x: usize, y: usize) -> NamedRule {
    NamedRule::gate(Gate::polygon(x, y, square(20.0, 60.0)), &names()).unwrap()
}

fn not(other: PopulationId) -> NamedRule {
    NamedRule::boolean(Rule::Not(other)).unwrap()
}

fn linear() -> Scale {
    Scale::linear(0.0, 100.0).unwrap()
}

fn biex(width_basis: f64) -> Scale {
    Scale::biex(BiexSettings {
        pos: 4.42,
        neg: 0.0,
        width_basis,
        max_range: 262_144.0,
    })
    .unwrap()
}

fn compensation(name: &str, spill: f64) -> SpilloverMatrix {
    let detectors = vec!["B530-A".to_owned(), "YG585-A".to_owned()];
    SpilloverMatrix::compensation(name, detectors, vec![1.0, spill, 0.02, 1.0]).unwrap()
}

fn spectral() -> SpilloverMatrix {
    let outputs = vec![
        Output::labelled("V450-A", "BV421"),
        Output {
            detector: "B530-A".into(),
            label: None,
            infix: Some("FITC".into()),
        },
    ];
    let detectors = ["V450-A", "V525-A", "B530-A"].map(String::from).to_vec();
    let values = vec![1.0, 0.31, 0.004, -0.0, 0.07, 1.0];
    let mut matrix = SpilloverMatrix::spectral("Unmixing 1", outputs, detectors, values).unwrap();
    matrix.prefix = "Unmixed-".into();
    matrix.suffix = " (A8)".into();
    matrix.attributes = vec![
        ("version".into(), "FlowJo-10.10.1".into()),
        ("status".into(), "FINALIZED".into()),
    ];
    matrix.set_weights(Some(vec![1.0, 0.5, 2.0])).unwrap();
    matrix
}

#[test]
fn every_object_reads_back_as_written() {
    let gates = [
        Gate::polygon(0, 1, square(-3.5, 1.0e5)),
        Gate::polygon(2, 2, square(1.0, 2.0)),
        Gate::rectangle(1, 4, Interval::closed(1.0, 2.0), Interval::at_least(-0.0)),
        Gate::range(3, Interval::below(1000.0)),
        Gate::ellipse(4, 0, [[100.0, 100.0], [120.0, 90.0]], 80.0)
            .invert()
            .with_resolution(512),
    ];
    let rules = gates
        .into_iter()
        .map(|gate| NamedRule::gate(gate, &names()).unwrap())
        .chain([
            not(PopulationId(7)),
            NamedRule::boolean(Rule::And(vec![PopulationId(7), PopulationId(u64::MAX)])).unwrap(),
            NamedRule::boolean(Rule::Or(vec![PopulationId(1)])).unwrap(),
        ]);
    for (at, rule) in rules.enumerate() {
        let population = StoredPopulation {
            name: format!("CD4+ T cells, \u{3b1}\u{3b2} {at}"),
            parent: (at % 2 == 1).then_some(PopulationId(at as u64)),
            rule,
        };
        let bytes = population.to_bytes();
        let read = StoredPopulation::from_bytes(&bytes).unwrap();
        assert_eq!(read, population);
        assert_eq!(read.to_bytes(), bytes);
    }

    for matrix in [compensation("Comp 1", 0.12), spectral()] {
        let bytes = matrix_to_bytes(&matrix);
        let read = matrix_from_bytes(&bytes).unwrap();
        assert_eq!(read, matrix);
        assert_eq!(matrix_to_bytes(&read), bytes);
    }
    // The sign of a zero is kept, since every number is stored bit for bit.
    let read = matrix_from_bytes(&matrix_to_bytes(&spectral())).unwrap();
    assert!(read.value(1, 0).unwrap().is_sign_negative());

    for id in [0, 1, u64::MAX] {
        assert_eq!(
            assignment_from_bytes(&assignment_to_bytes(MatrixId(id))).unwrap(),
            MatrixId(id)
        );
    }
}

#[test]
fn a_stored_gate_names_its_parameters() {
    // Drawn on SSC-A against Comp-B530-A, positions 1 and 3 of the sample.
    let rule = gate(1, 3);
    assert_eq!(rule.parameters(), ["SSC-A", "Comp-B530-A"]);
    let Rule::Gate(stored) = rule.rule() else {
        panic!("a gate")
    };
    assert_eq!(stored.parameters(), (0, Some(1)));

    // Another sample holds the same parameters in another order.
    let other = ["Comp-B530-A", "Time", "SSC-A"].map(String::from);
    let position = |name: &str| other.iter().position(|n| n == name);
    let Rule::Gate(fitted) = rule.on(position).unwrap() else {
        panic!("a gate")
    };
    assert_eq!(fitted, Gate::polygon(2, 0, square(20.0, 60.0)));
    // A sample without one of them cannot take the gate.
    assert_eq!(rule.on(|name| (name == "SSC-A").then_some(0)), Err("Comp-B530-A"));

    // The same parameter on both axes is named once, and a range gate has one.
    let diagonal = gate(2, 2);
    assert_eq!(diagonal.parameters(), ["B530-A"]);
    assert_eq!(
        diagonal.on(|_| Some(9)).unwrap(),
        Rule::Gate(Gate::polygon(9, 9, square(20.0, 60.0)))
    );
    let range = NamedRule::gate(Gate::range(4, Interval::closed(0.0, 1.0)), &names()).unwrap();
    assert_eq!(range.parameters(), ["Time"]);
    assert_eq!(
        range.on(|_| Some(6)).unwrap(),
        Rule::Gate(Gate::range(6, Interval::closed(0.0, 1.0)))
    );

    // What cannot be stored is refused when the rule is made.
    assert!(NamedRule::gate(Gate::polygon(0, 5, square(0.0, 1.0)), &names()).is_err());
    assert!(NamedRule::gate(Gate::polygon(0, 1, vec![[0.0, 0.0]]), &names()).is_err());
    assert!(NamedRule::boolean(Rule::And(Vec::new())).is_err());
    assert!(NamedRule::boolean(Rule::Gate(Gate::polygon(0, 1, square(0.0, 1.0)))).is_err());
}

/// Cuts and changes `bytes` every way a damaged file might. Every cut
/// must be an error, and no change may panic.
fn damage<T>(bytes: &[u8], read: impl Fn(&[u8]) -> Result<T, AnalysisError>) {
    assert!(read(bytes).is_ok());
    for cut in 0..bytes.len() {
        assert!(read(&bytes[..cut]).is_err(), "cut at {cut} of {}", bytes.len());
    }
    let mut longer = bytes.to_vec();
    longer.push(0);
    assert!(read(&longer).is_err());
    let mut newer = bytes.to_vec();
    newer[0] = 2;
    assert!(read(&newer).is_err());
    for at in 0..bytes.len() {
        for change in [0x01, 0x80, 0xFF] {
            let mut damaged = bytes.to_vec();
            damaged[at] ^= change;
            let _ = read(&damaged);
        }
    }
}

#[test]
fn damaged_bytes_are_errors() {
    let population = StoredPopulation {
        name: "Cells".into(),
        parent: Some(PopulationId(3)),
        rule: gate(0, 1),
    };
    damage(&population.to_bytes(), StoredPopulation::from_bytes);
    let boolean = StoredPopulation {
        name: "Either".into(),
        parent: None,
        rule: NamedRule::boolean(Rule::Or(vec![PopulationId(1), PopulationId(2)])).unwrap(),
    };
    damage(&boolean.to_bytes(), StoredPopulation::from_bytes);
    damage(&matrix_to_bytes(&compensation("Comp 1", 0.12)), matrix_from_bytes);
    damage(&matrix_to_bytes(&spectral()), matrix_from_bytes);
    damage(&assignment_to_bytes(MatrixId(5)), assignment_from_bytes);

    // Bytes that read as a matrix but are not a usable one: the last
    // coefficient, just before the byte that says there are no weights,
    // is not a number.
    let mut bytes = matrix_to_bytes(&compensation("Comp 1", 0.12));
    let last = bytes.len() - 1;
    bytes[last - 8..last].copy_from_slice(&f64::NAN.to_bits().to_le_bytes());
    assert!(matrix_from_bytes(&bytes).is_err());
}

#[test]
fn the_model_names_an_object_it_cannot_read() {
    let mut w = Workspace::new("damaged");
    let cells = w.add("s1", "Cells", None, gate(0, 1));
    w.set_scale("s1", "FSC-A", linear());
    let good = Model::load(&w.file).unwrap();

    // Each kind in turn holds something that cannot be read. The model
    // refuses the step and stays as it was.
    let junk: [(&str, String); 5] = [
        (POPULATION_KIND, population_key("s1", PopulationId(900))),
        (POPULATION_KIND, "not a population id".to_owned()),
        (SCALE_KIND, scale_key("s1", "SSC-A")),
        (MATRIX_KIND, "12".to_owned()),
        (SAMPLE_MATRIX_KIND, "s1".to_owned()),
    ];
    for (kind, id) in junk {
        let step = w
            .file
            .edit("test.damage", "Damage", |edit| {
                edit.put(kind, &id, b"\x01junk")?;
                // A good change in the same step must not get in either.
                edit.put(SCALE_KIND, &scale_key("s1", "Time"), &linear().to_bytes())?;
                Ok(())
            })
            .unwrap()
            .unwrap();
        let error = w.model.apply(&w.file, &step).unwrap_err();
        let AnalysisError::Stored {
            kind: named_kind,
            id: named_id,
            ..
        } = &error
        else {
            panic!("{error}")
        };
        assert_eq!((named_kind.as_str(), named_id.as_str()), (kind, id.as_str()));
        assert_eq!(w.model, good);
        assert!(matches!(Model::load(&w.file), Err(AnalysisError::Stored { .. })));

        // A command that has to read the damaged object is refused too.
        if id == population_key("s1", PopulationId(900)) {
            w.refused(&RemovePopulation {
                tree: "s1".into(),
                id: cells,
            });
        }
        let undone = w.file.undo().unwrap().unwrap();
        w.follow(&undone);
        assert_eq!(w.model, good);
    }

    // Objects of other kinds are not this crate's and change nothing here.
    let step = w
        .file
        .edit("sample.add", "Add sample", |edit| {
            Ok(edit.put("sample", "1", b"A01.fcs")?)
        })
        .unwrap()
        .unwrap();
    assert!(w.follow(&step).is_empty());
}

#[test]
fn every_command_undoes_and_redoes() {
    let mut w = Workspace::new("commands");
    // states[n] is what the file holds after n commands.
    let mut states = vec![w.snapshot()];

    let cells = w.add("s1", "Cells", None, gate(0, 1));
    states.push(w.snapshot());
    let singlets = w.add("s1", "Singlets", Some(cells), gate(0, 2));
    states.push(w.snapshot());
    let rest = w.add("s1", "Not singlets", Some(cells), not(singlets));
    states.push(w.snapshot());
    assert!(cells < singlets && singlets < rest);

    let (step, changes) = w.run(&SetRule {
        tree: "s1".into(),
        id: cells,
        rule: gate(1, 0),
        nudge: false,
    });
    assert_eq!(step.kind, "population.rule");
    assert_eq!(changes.trees, ["s1"]);
    assert_eq!(
        w.model.tree("s1").unwrap().population(cells).unwrap().rule,
        gate(1, 0)
    );
    states.push(w.snapshot());

    w.run(&RenamePopulation {
        tree: "s1".into(),
        id: singlets,
        name: "Single cells".into(),
    });
    assert_eq!(w.names_of("s1")[1], (singlets, "Single cells".to_owned()));
    states.push(w.snapshot());

    w.set_scale("s1", "FSC-A", linear());
    states.push(w.snapshot());
    w.set_scale("s1", "Comp-B530-A", biex(-10.0));
    states.push(w.snapshot());
    assert_eq!(w.model.tree("s1").unwrap().scale("FSC-A"), Some(&linear()));
    assert_eq!(w.model.tree("s1").unwrap().scales().count(), 2);

    let matrix = w.put_matrix(compensation("Comp 1", 0.12));
    states.push(w.snapshot());
    let (step, changes) = w.run(&PutMatrix {
        id: Some(matrix),
        matrix: compensation("Comp 1", 0.15),
    });
    assert!(created_matrices(&step).is_empty());
    assert_eq!(changes.matrices, [matrix]);
    assert_eq!(w.model.matrix(matrix), Some(&compensation("Comp 1", 0.15)));
    states.push(w.snapshot());

    for tree in ["s1", "s2"] {
        let (_, changes) = w.run(&AssignMatrix {
            tree: tree.into(),
            matrix: Some(matrix),
        });
        assert_eq!(changes.trees, [tree]);
        assert!(changes.matrices.is_empty());
        states.push(w.snapshot());
    }
    assert_eq!(w.model.matrix_of("s2"), Some(matrix));
    assert_eq!(w.model.assigned_to(matrix).collect::<Vec<_>>(), ["s1", "s2"]);

    let (_, changes) = w.run(&CopyTree {
        from: "s1".into(),
        to: vec!["s2".into(), "s3".into()],
        replace: false,
        scales: true,
    });
    assert_eq!(changes.trees, ["s2", "s3"]);
    states.push(w.snapshot());

    let (step, _) = w.run(&RemovePopulation {
        tree: "s1".into(),
        id: cells,
    });
    assert_eq!(step.changes.len(), 3);
    assert!(w.names_of("s1").is_empty());
    states.push(w.snapshot());

    w.run(&SetScale {
        tree: "s1".into(),
        parameter: "FSC-A".into(),
        scale: None,
        nudge: false,
    });
    assert_eq!(w.model.tree("s1").unwrap().scale("FSC-A"), None);
    states.push(w.snapshot());

    w.run(&AssignMatrix {
        tree: "s2".into(),
        matrix: None,
    });
    assert_eq!(w.model.matrix_of("s2"), None);
    states.push(w.snapshot());

    let (_, changes) = w.run(&RemoveTree { tree: "s3".into() });
    assert_eq!(changes.trees, ["s3"]);
    assert!(w.model.tree("s3").is_none());
    states.push(w.snapshot());

    let (_, changes) = w.run(&RemoveMatrix { id: matrix });
    assert_eq!(changes.trees, ["s1"]);
    assert_eq!(changes.matrices, [matrix]);
    assert_eq!(w.model.matrices().count(), 0);
    assert_eq!(w.model.matrix_of("s1"), None);
    states.push(w.snapshot());

    let (step, changes) = w.run(&Batch::new(
        "Set up sample 4",
        vec![
            Box::new(SetScale {
                tree: "s4".into(),
                parameter: "FSC-A".into(),
                scale: Some(linear()),
                nudge: false,
            }),
            Box::new(AddPopulation {
                tree: "s4".into(),
                name: "Cells".into(),
                parent: None,
                rule: gate(0, 1),
            }),
            Box::new(PutMatrix {
                id: None,
                matrix: spectral(),
            }),
        ],
    ));
    assert_eq!(
        (step.kind.as_str(), step.label.as_str()),
        ("batch", "Set up sample 4")
    );
    assert_eq!(changes.trees, ["s4"]);
    assert_eq!(changes.matrices, created_matrices(&step));
    states.push(w.snapshot());

    // Every state is different from the one before, so each undo below
    // has something to get wrong.
    for pair in states.windows(2) {
        assert_ne!(pair[0], pair[1]);
    }

    for (done, state) in states.iter().enumerate().rev().skip(1) {
        w.undo();
        assert_eq!(&w.snapshot(), state, "undo to {done}");
    }
    assert!(w.file.undo().unwrap().is_none());
    assert_eq!(w.model, Model::default());
    for (done, state) in states.iter().enumerate().skip(1) {
        w.redo();
        assert_eq!(&w.snapshot(), state, "redo to {done}");
    }
    assert!(w.file.redo().unwrap().is_none());

    // The file is the whole of it: a model loaded after closing and
    // opening is the same, and the history is still there to undo.
    let Workspace { file, model, dir } = w;
    file.close().unwrap();
    let mut file = WorkspaceFile::open_with(dir.file(), options()).unwrap();
    let mut reopened = Model::load(&file).unwrap();
    assert_eq!(reopened, model);
    let step = file.undo().unwrap().unwrap();
    assert_eq!(reopened.apply(&file, &step).unwrap().trees, ["s4"]);
    assert!(reopened.tree("s4").is_none());
}

#[test]
fn a_chain_nests_each_population_in_the_one_before() {
    let mut w = Workspace::new("chain");
    let outer = w.add("s1", "Outer", None, gate(0, 1));
    let (step, _) = w.run(&AddChain {
        tree: "s1".into(),
        parent: Some(outer),
        populations: vec![
            ("Cells".into(), gate(0, 1)),
            ("Single Cells".into(), gate(0, 2)),
            ("Live".into(), gate(1, 2)),
        ],
    });
    let created: Vec<PopulationId> = created_populations(&step).into_iter().map(|(_, id)| id).collect();
    assert_eq!(created.len(), 3);
    let stored: BTreeMap<PopulationId, (String, Option<PopulationId>)> = w
        .model
        .tree("s1")
        .into_iter()
        .flat_map(|def| def.populations())
        .map(|(id, population)| (id, (population.name.clone(), population.parent)))
        .collect();
    let mut parent = outer;
    for (id, name) in created.iter().zip(["Cells", "Single Cells", "Live"]) {
        assert_eq!(stored[id], (name.to_owned(), Some(parent)));
        parent = *id;
    }
    // One undo takes the whole series away.
    w.undo();
    assert_eq!(w.names_of("s1"), [(outer, "Outer".to_owned())]);
}

#[test]
fn a_population_cannot_depend_on_itself() {
    let mut w = Workspace::new("cycle");
    for name in names() {
        w.set_scale("s1", &name, linear());
    }
    let a = w.add("s1", "A", None, gate(0, 1));
    let b = w.add("s1", "B", None, not(a));
    let child = w.add("s1", "Child of A", Some(a), gate(0, 2));
    let elsewhere = w.add("s2", "Elsewhere", None, gate(0, 1));
    let set = |id, rule| SetRule {
        tree: "s1".into(),
        id,
        rule,
        nudge: false,
    };

    // Itself, through a boolean gate, and through a population gated from it.
    assert!(w.refused(&set(a, not(a))).contains("depend on itself"));
    assert!(w.refused(&set(a, not(b))).contains("depend on itself"));
    let both = NamedRule::boolean(Rule::And(vec![elsewhere, child])).unwrap();
    assert!(w.refused(&set(a, both)).contains("not in the gating tree"));
    let all = NamedRule::boolean(Rule::Or(vec![b, child])).unwrap();
    assert!(w.refused(&set(a, all)).contains("depend on itself"));

    // A population of another tree, or one that does not exist, cannot be
    // named or gated from.
    assert!(
        w.refused(&set(b, not(elsewhere)))
            .contains("not in the gating tree")
    );
    assert!(
        w.refused(&set(PopulationId(999), gate(0, 1)))
            .contains("no population")
    );
    let orphan = |parent, rule| AddPopulation {
        tree: "s1".into(),
        name: "Orphan".into(),
        parent,
        rule,
    };
    w.refused(&orphan(Some(elsewhere), gate(0, 1)));
    w.refused(&orphan(None, not(PopulationId(999))));
    w.refused(&orphan(None, not(elsewhere)));

    // What does not close a loop is allowed, also when it names a
    // population that was made later.
    w.run(&set(b, not(child)));
    w.run(&set(a, gate(2, 3)));
    let resolved = w.model.resolve("s1", &names());
    assert!(resolved.unresolved.is_empty());
    let order: Vec<PopulationId> = resolved.tree.populations().iter().map(|p| p.id).collect();
    assert_eq!(order, [a, child, b]);
}

#[test]
fn removing_takes_the_dependents_and_one_undo_brings_them_back() {
    let mut w = Workspace::new("remove");
    let cells = w.add("s1", "Cells", None, gate(0, 1));
    let singlets = w.add("s1", "Singlets", Some(cells), gate(0, 2));
    let live = w.add("s1", "Live", Some(singlets), gate(2, 3));
    let other = w.add("s1", "Other", None, gate(1, 2));
    let unrelated = w.add("s1", "Unrelated", Some(other), gate(0, 4));
    let doublets = w.add("s1", "Doublets", Some(cells), gate(0, 3));
    // Boolean gates that name the ones above, one of them made before
    // the population it ends up naming.
    let early = w.add("s1", "Early", None, not(other));
    let either = w.add(
        "s1",
        "Either",
        None,
        NamedRule::boolean(Rule::Or(vec![other, live])).unwrap(),
    );
    let late = w.add("s1", "Late", Some(other), gate(3, 4));
    w.run(&SetRule {
        tree: "s1".into(),
        id: early,
        rule: not(either),
        nudge: false,
    });
    let in_s2 = w.add("s2", "Cells", None, gate(0, 1));
    let before = w.snapshot();

    let (step, changes) = w.run(&RemovePopulation {
        tree: "s1".into(),
        id: singlets,
    });
    // Singlets, Live gated from it, Either that names Live, and Early
    // that names Either.
    let gone: BTreeSet<String> = [singlets, live, either, early]
        .map(|id| population_key("s1", id))
        .into();
    assert_eq!(
        step.changes.iter().map(|c| c.id.clone()).collect::<BTreeSet<_>>(),
        gone
    );
    assert_eq!(changes.trees, ["s1"]);
    let left: Vec<PopulationId> = w.names_of("s1").into_iter().map(|(id, _)| id).collect();
    assert_eq!(left, [cells, other, unrelated, doublets, late]);
    assert_eq!(w.names_of("s2"), [(in_s2, "Cells".to_owned())]);

    assert_eq!(w.undo().trees, ["s1"]);
    assert_eq!(w.snapshot(), before);
    assert_eq!(w.names_of("s1").len(), 9);
    w.redo();
    assert_eq!(w.names_of("s1").len(), 5);

    w.refused(&RemovePopulation {
        tree: "s1".into(),
        id: singlets,
    });
    w.refused(&RenamePopulation {
        tree: "s2".into(),
        id: cells,
        name: "Wrong tree".into(),
    });
}

#[test]
fn a_matrix_edit_changes_only_the_samples_that_use_it() {
    let mut w = Workspace::new("matrix");
    let first = w.put_matrix(compensation("Comp 1", 0.12));
    let second = w.put_matrix(spectral());
    for (tree, matrix) in [("s1", first), ("s2", first), ("s3", second)] {
        w.run(&AssignMatrix {
            tree: tree.into(),
            matrix: Some(matrix),
        });
    }
    w.add("s4", "Cells", None, gate(0, 1));

    let (_, changes) = w.run(&PutMatrix {
        id: Some(first),
        matrix: compensation("Comp 1", 0.2),
    });
    assert_eq!(changes.trees, ["s1", "s2"]);
    assert_eq!(changes.matrices, [first]);
    let undone = w.undo();
    assert_eq!(
        (undone.trees, undone.matrices),
        (vec!["s1".to_owned(), "s2".into()], vec![first])
    );
    assert_eq!(w.model.matrix(first), Some(&compensation("Comp 1", 0.12)));

    // Writing the matrix it already is changes nothing, so there is no step.
    let same = PutMatrix {
        id: Some(first),
        matrix: compensation("Comp 1", 0.12),
    };
    assert!(w.file.execute(&same).unwrap().is_none());

    // Moving a sample to another matrix names that sample alone.
    let (_, changes) = w.run(&AssignMatrix {
        tree: "s2".into(),
        matrix: Some(second),
    });
    assert_eq!(changes.trees, ["s2"]);
    assert_eq!(w.model.assigned_to(second).collect::<Vec<_>>(), ["s2", "s3"]);

    // Removing a matrix leaves its samples with none, in the same step.
    let (step, changes) = w.run(&RemoveMatrix { id: second });
    assert_eq!(step.changes.len(), 3);
    assert_eq!(changes.trees, ["s2", "s3"]);
    assert_eq!(w.model.matrix_of("s3"), None);
    assert_eq!(w.model.matrix_of("s1"), Some(first));
    let undone = w.undo();
    assert_eq!(undone.trees, ["s2", "s3"]);
    assert_eq!(w.model.matrix_of("s3"), Some(second));
    assert_eq!(w.model.matrix(second), Some(&spectral()));

    w.refused(&RemoveMatrix { id: MatrixId(999) });
    w.refused(&AssignMatrix {
        tree: "s1".into(),
        matrix: Some(MatrixId(999)),
    });
    w.refused(&PutMatrix {
        id: Some(MatrixId(999)),
        matrix: spectral(),
    });
}

#[test]
fn copying_a_tree_gives_every_copy_its_own_populations() {
    let mut w = Workspace::new("copy");
    let cells = w.add("s1", "Cells", None, gate(0, 1));
    let rest = w.add("s1", "Rest", Some(cells), gate(0, 2));
    let singlets = w.add("s1", "Singlets", Some(cells), gate(0, 2));
    // Rest names Singlets, which was made after it.
    w.run(&SetRule {
        tree: "s1".into(),
        id: rest,
        rule: not(singlets),
        nudge: false,
    });
    w.set_scale("s1", "FSC-A", linear());
    w.set_scale("s1", "SSC-A", biex(-10.0));
    let old = w.add("s2", "Old gate", None, gate(3, 4));
    w.set_scale("s2", "SSC-A", linear());
    w.set_scale("s2", "Time", linear());
    let before = w.snapshot();

    let copy = |replace, scales| CopyTree {
        from: "s1".into(),
        to: ["s2", "s3", "s1", "s3"].map(String::from).to_vec(),
        replace,
        scales,
    };
    let (step, changes) = w.run(&copy(false, false));
    assert_eq!(changes.trees, ["s2", "s3"]);
    assert_eq!(created_populations(&step).len(), 6);
    assert_eq!(w.names_of("s1").len(), 3);
    assert_eq!(w.names_of("s2").len(), 4);
    assert_eq!(w.names_of("s2")[0], (old, "Old gate".to_owned()));
    assert_eq!(w.model.tree("s3").unwrap().scales().count(), 0);

    // In each copy, parents and operands are the copies in the same tree.
    let source = w.model.tree("s1").unwrap();
    for tree in ["s2", "s3"] {
        let def = w.model.tree(tree).unwrap();
        let by_name = |name: &str| {
            let mut found = def.populations().filter(|(_, p)| p.name == name);
            let (id, population) = found.next().unwrap();
            assert!(found.next().is_none());
            assert!(source.population(id).is_none(), "a copy has a new id");
            (id, population)
        };
        let (new_cells, copied_cells) = by_name("Cells");
        let (_, copied_rest) = by_name("Rest");
        let (new_singlets, copied_singlets) = by_name("Singlets");
        assert_eq!(copied_cells, source.population(cells).unwrap());
        assert_eq!(copied_singlets.parent, Some(new_cells));
        assert_eq!(copied_singlets.rule, gate(0, 2));
        assert_eq!(copied_rest.parent, Some(new_cells));
        assert_eq!(copied_rest.rule, not(new_singlets));
    }

    assert_eq!(w.undo().trees, ["s2", "s3"]);
    assert_eq!(w.snapshot(), before);

    // Replacing makes the target's tree the source's, and scales can go along.
    w.run(&copy(true, true));
    for tree in ["s2", "s3"] {
        let copied: Vec<String> = w.names_of(tree).into_iter().map(|(_, name)| name).collect();
        // Copies are made in the order the engine takes them, so Singlets
        // comes before Rest, which names it.
        assert_eq!(copied, ["Cells", "Singlets", "Rest"]);
        let def = w.model.tree(tree).unwrap();
        assert_eq!(def.scale("FSC-A"), Some(&linear()));
        assert_eq!(def.scale("SSC-A"), Some(&biex(-10.0)));
    }
    // A scale of the target that the source does not have stays.
    assert_eq!(w.model.tree("s2").unwrap().scale("Time"), Some(&linear()));
    assert_eq!(w.model.tree("s3").unwrap().scale("Time"), None);
    w.undo();
    assert_eq!(w.snapshot(), before);

    // Copying an empty tree over a tree clears its populations.
    w.run(&CopyTree {
        from: "empty".into(),
        to: vec!["s2".into()],
        replace: true,
        scales: false,
    });
    assert!(w.names_of("s2").is_empty());
    w.refused(&CopyTree {
        from: "s1".into(),
        to: vec!["bad|key".into()],
        replace: false,
        scales: false,
    });
}

/// 100 events on a diagonal, and the same events with the two parameters
/// in the other order.
fn diagonal() -> (Columns, Columns) {
    let x: Vec<f64> = (0..100).map(f64::from).collect();
    let y: Vec<f64> = (0..100).map(|i| f64::from(i) / 2.0).collect();
    (
        Columns::new(vec![x.clone(), y.clone()]).unwrap(),
        Columns::new(vec![y, x]).unwrap(),
    )
}

#[test]
fn stored_gates_evaluate_on_samples_with_other_parameter_orders() {
    let mut w = Workspace::new("evaluate");
    let ab = ["A", "B"].map(String::from);
    let ba = ["B", "A"].map(String::from);
    let (mut events_ab, mut events_ba) = diagonal();

    let outline = vec![[10.0, 0.0], [70.0, 0.0], [70.0, 30.0], [10.0, 30.0]];
    let drawn = Gate::polygon(0, 1, outline);
    let cells = w.add("s1", "Cells", None, NamedRule::gate(drawn.clone(), &ab).unwrap());
    let upper = w.add(
        "s1",
        "Upper",
        Some(cells),
        NamedRule::gate(Gate::range(1, Interval::at_least(20.0)), &ab).unwrap(),
    );
    let lower = w.add("s1", "Lower", Some(cells), not(upper));

    // Without scales nothing can be evaluated, and the model says why.
    let resolved = w.model.resolve("s1", &ab);
    assert!(resolved.tree.is_empty());
    assert_eq!(resolved.unresolved[&cells], Unresolved::MissingScale("A".into()));
    assert_eq!(resolved.unresolved[&upper], Unresolved::DependsOn(cells));
    assert_eq!(resolved.unresolved[&lower], Unresolved::DependsOn(cells));
    w.set_scale("s1", "A", linear());
    w.set_scale("s1", "B", linear());

    let resolved = w.model.resolve("s1", &ab);
    assert!(resolved.unresolved.is_empty());
    let evaluation = resolved.tree.evaluate(&resolved.scales, &mut events_ab).unwrap();
    let counts = [cells, upper, lower].map(|id| evaluation.count(id).unwrap());
    // The same gate handed to the engine directly gives the same count.
    let mut by_hand = flowgo_gate::GatingTree::new();
    by_hand.add_gate(cells, "Cells", None, drawn).unwrap();
    assert_eq!(
        by_hand
            .evaluate(&resolved.scales, &mut events_ab)
            .unwrap()
            .count(cells),
        Some(counts[0])
    );
    assert!(counts[0] > 40 && counts[1] > 0 && counts[2] > 0);
    assert_eq!(counts[1] + counts[2], counts[0]);

    // Applied to a sample that holds B before A, the gates find the same
    // events.
    w.run(&CopyTree {
        from: "s1".into(),
        to: vec!["s2".into()],
        replace: true,
        scales: true,
    });
    let resolved = w.model.resolve("s2", &ba);
    assert!(resolved.unresolved.is_empty());
    let evaluation = resolved.tree.evaluate(&resolved.scales, &mut events_ba).unwrap();
    let copied: Vec<u64> = evaluation.counts().map(|(_, count)| count).collect();
    assert_eq!(copied, counts);

    // A sample without B keeps what it can evaluate: nothing here, since
    // every population hangs on a gate that needs B.
    let only_a = ["A".to_owned()];
    let resolved = w.model.resolve("s1", &only_a);
    assert!(resolved.tree.is_empty());
    assert_eq!(
        resolved.unresolved[&cells],
        Unresolved::MissingParameter("B".into())
    );
    // A gate on A alone still evaluates there, next to the ones that cannot.
    let on_a = w.add(
        "s1",
        "On A",
        None,
        NamedRule::gate(Gate::range(0, Interval::below(50.0)), &ab).unwrap(),
    );
    let resolved = w.model.resolve("s1", &only_a);
    assert_eq!(resolved.tree.populations().len(), 1);
    assert_eq!(resolved.unresolved.len(), 3);
    let mut events_a = Columns::new(vec![(0..100).map(f64::from).collect()]).unwrap();
    let evaluation = resolved.tree.evaluate(&resolved.scales, &mut events_a).unwrap();
    assert!(evaluation.count(on_a).unwrap() > 40);
    w.undo();

    // A drag is many small edits and one step of undo.
    for shift in [5.0, 10.0, 40.0] {
        let moved = vec![
            [10.0 + shift, 0.0],
            [70.0 + shift, 0.0],
            [70.0 + shift, 30.0],
            [10.0 + shift, 30.0],
        ];
        w.run(&SetRule {
            tree: "s1".into(),
            id: cells,
            rule: NamedRule::gate(Gate::polygon(0, 1, moved), &ab).unwrap(),
            nudge: true,
        });
    }
    let count_now = |w: &Workspace, events: &mut Columns| {
        let resolved = w.model.resolve("s1", &ab);
        let evaluation = resolved.tree.evaluate(&resolved.scales, events).unwrap();
        evaluation.count(cells).unwrap()
    };
    assert!(count_now(&w, &mut events_ab) < counts[0]);
    assert_eq!(w.undo().trees, ["s1"]);
    assert_eq!(count_now(&w, &mut events_ab), counts[0]);
    w.redo();
    assert!(count_now(&w, &mut events_ab) < counts[0]);
    // A change that is not a nudge is a step of its own.
    w.run(&SetRule {
        tree: "s1".into(),
        id: upper,
        rule: NamedRule::gate(Gate::range(1, Interval::at_least(25.0)), &ab).unwrap(),
        nudge: false,
    });
    w.undo();
    assert!(count_now(&w, &mut events_ab) < counts[0]);
}

#[test]
fn populations_come_out_in_an_order_the_engine_takes() {
    let mut w = Workspace::new("order");
    for name in names() {
        w.set_scale("s1", &name, linear());
    }
    let first = w.add("s1", "First", None, gate(0, 1));
    let second = w.add("s1", "Second", None, gate(0, 1));
    let third = w.add("s1", "Third", Some(second), gate(1, 2));
    let fourth = w.add("s1", "Fourth", None, gate(2, 3));
    // First now names Fourth, which was made after everything else.
    w.run(&SetRule {
        tree: "s1".into(),
        id: first,
        rule: not(fourth),
        nudge: false,
    });
    let resolved = w.model.resolve("s1", &names());
    assert!(resolved.unresolved.is_empty());
    let order: Vec<PopulationId> = resolved.tree.populations().iter().map(|p| p.id).collect();
    assert_eq!(order, [second, third, fourth, first]);

    // Objects written around the commands can name what is not there, or
    // each other in a loop. They are listed, and the rest still resolves.
    let dangling = StoredPopulation {
        name: "Dangling".into(),
        parent: Some(PopulationId(5000)),
        rule: gate(0, 1),
    };
    let looped = |other| StoredPopulation {
        name: "Loop".into(),
        parent: None,
        rule: not(PopulationId(other)),
    };
    let below = StoredPopulation {
        name: "Below the loop".into(),
        parent: Some(PopulationId(6001)),
        rule: gate(0, 1),
    };
    let step = w
        .file
        .edit("test.write", "Write around the commands", |edit| {
            for (id, population) in [
                (6000, &dangling),
                (6001, &looped(6002)),
                (6002, &looped(6001)),
                (6003, &below),
            ] {
                edit.put(
                    POPULATION_KIND,
                    &population_key("s1", PopulationId(id)),
                    &population.to_bytes(),
                )?;
            }
            Ok(())
        })
        .unwrap()
        .unwrap();
    w.follow(&step);
    let resolved = w.model.resolve("s1", &names());
    assert_eq!(resolved.tree.len(), 4);
    let why = |id| resolved.unresolved[&PopulationId(id)].clone();
    assert_eq!(why(6000), Unresolved::MissingPopulation(PopulationId(5000)));
    assert_eq!(why(6001), Unresolved::DependsOn(PopulationId(6002)));
    assert_eq!(why(6002), Unresolved::DependsOn(PopulationId(6001)));
    assert_eq!(why(6003), Unresolved::DependsOn(PopulationId(6001)));
    // Such a tree is not copied, since the copy would be as broken.
    w.refused(&CopyTree {
        from: "s1".into(),
        to: vec!["s2".into()],
        replace: false,
        scales: false,
    });
}

#[test]
fn equal_scales_share_one_table() {
    let mut w = Workspace::new("scales");
    let table = |model: &Model, tree: &str, parameter: &str| match model.tree(tree).unwrap().scale(parameter)
    {
        Some(Scale::Biex(table)) => Arc::clone(table),
        other => panic!("{other:?}"),
    };
    w.run(&Batch::new(
        "Set scales",
        ["s1", "s2", "s3"]
            .into_iter()
            .map(|tree| -> Box<dyn Command + Send> {
                Box::new(SetScale {
                    tree: tree.into(),
                    parameter: "Comp-B530-A".into(),
                    scale: Some(biex(-10.0)),
                    nudge: false,
                })
            })
            .collect(),
    ));
    w.set_scale("s1", "B530-A", biex(-10.0));
    w.set_scale("s3", "B530-A", biex(-100.0));
    for model in [&w.model, &Model::load(&w.file).unwrap()] {
        let shared = table(model, "s1", "Comp-B530-A");
        assert!(Arc::ptr_eq(&shared, &table(model, "s2", "Comp-B530-A")));
        assert!(Arc::ptr_eq(&shared, &table(model, "s3", "Comp-B530-A")));
        assert!(Arc::ptr_eq(&shared, &table(model, "s1", "B530-A")));
        assert!(!Arc::ptr_eq(&shared, &table(model, "s3", "B530-A")));
    }

    // Each step of a slider is merged into one undo, and the scales it
    // passed through are not kept.
    let held = table(&w.model, "s1", "B530-A");
    let before = Arc::strong_count(&held);
    for width in [-20.0, -30.0, -40.0] {
        w.run(&SetScale {
            tree: "s2".into(),
            parameter: "Comp-B530-A".into(),
            scale: Some(biex(width)),
            nudge: true,
        });
    }
    assert_eq!(Arc::strong_count(&held), before - 1);
    w.undo();
    assert_eq!(Arc::strong_count(&held), before);
    assert_eq!(
        w.model.tree("s2").unwrap().scale("Comp-B530-A"),
        Some(&biex(-10.0))
    );
}

#[test]
fn keys_keep_trees_apart() {
    assert!(check_tree_key("17").is_ok());
    assert!(check_tree_key("").is_err());
    assert!(check_tree_key("1|7").is_err());
    assert_eq!(population_key("17", PopulationId(4)), "17|4");
    assert_eq!(parse_population_key("17|4"), Some(("17", PopulationId(4))));
    for bad in ["17", "17|", "|4", "17|04", "17|+4", "17|4|5", "17|x"] {
        assert_eq!(parse_population_key(bad), None, "{bad}");
    }
    // A parameter's name may hold the separator; a tree's key may not.
    assert_eq!(
        parse_scale_key(&scale_key("17", "CD4|PE-A")),
        Some(("17", "CD4|PE-A"))
    );
    assert_eq!(parse_scale_key("17|"), None);

    let mut w = Workspace::new("keys");
    // Tree 1 and tree 17 share a prefix and nothing else.
    let in_1 = w.add("1", "Cells", None, gate(0, 1));
    let in_17 = w.add("17", "Cells", None, gate(0, 1));
    w.set_scale("1", "CD4|PE-A", linear());
    w.set_scale("17", "CD4|PE-A", biex(-10.0));
    assert_eq!(w.model.tree("1").unwrap().scale("CD4|PE-A"), Some(&linear()));
    let (_, changes) = w.run(&RemoveTree { tree: "1".into() });
    assert_eq!(changes.trees, ["1"]);
    assert!(w.model.tree("1").is_none());
    assert_eq!(w.names_of("17"), [(in_17, "Cells".to_owned())]);
    assert_eq!(w.model.tree("17").unwrap().scale("CD4|PE-A"), Some(&biex(-10.0)));
    w.undo();
    assert_eq!(w.names_of("1"), [(in_1, "Cells".to_owned())]);

    for tree in ["", "a|b"] {
        w.refused(&AddPopulation {
            tree: tree.into(),
            name: "Cells".into(),
            parent: None,
            rule: gate(0, 1),
        });
        w.refused(&SetScale {
            tree: tree.into(),
            parameter: "FSC-A".into(),
            scale: Some(linear()),
            nudge: false,
        });
        w.refused(&RemoveTree { tree: tree.into() });
    }
    w.refused(&SetScale {
        tree: "1".into(),
        parameter: String::new(),
        scale: Some(linear()),
        nudge: false,
    });

    // A batch is all or nothing.
    w.refused(&Batch::new(
        "Half a batch",
        vec![
            Box::new(RenamePopulation {
                tree: "17".into(),
                id: in_17,
                name: "Renamed".into(),
            }),
            Box::new(RemoveMatrix { id: MatrixId(999) }),
        ],
    ));
    assert_eq!(w.names_of("17"), [(in_17, "Cells".to_owned())]);
}
