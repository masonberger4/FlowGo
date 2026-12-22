//! Runs real plugins in their own processes: Python through the bridge, R
//! when Rscript is installed, and plugins that crash, hang or write bad
//! results.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use flowgo_plugin::{Control, Input, PluginError, discover, find, run};

/// A fresh folder for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flowgo-plugin-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn install(root: &Path, id: &str, manifest: &str, entry: &str, script: &str) {
    let folder = root.join(id);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("plugin.json"), manifest).unwrap();
    fs::write(folder.join(entry), script).unwrap();
}

fn has_python() -> bool {
    ["python3", "python"].iter().any(|p| {
        Command::new(p)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    })
}

static NEVER: AtomicBool = AtomicBool::new(false);

fn ignore(_: u64, _: u64) {}

fn quiet(cancel: &AtomicBool) -> Control<'_> {
    Control {
        cancel,
        progress: &ignore,
    }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

const SPLIT: &str = r#"{
  "name": "Split", "version": "1.0", "runtime": "python", "entry": "split.py",
  "outputs": [{"name": "Side", "kind": "cluster"}, {"name": "Sum"}],
  "options": [{"name": "cut", "default": "5"}]
}"#;

const SPLIT_PY: &str = r#"
import flowgo_plugin as fg
names, rows = fg.read_input()
cut = float(fg.option("cut"))
fg.progress(1, 2)
assert names == ["FSC-A", "SSC A"], names
side = [1 if r[0] < cut else 2 for r in rows]
total = [r[0] + r[1] + fg.seed() for r in rows]
fg.write_output({"Sum": total, "Side": side})
"#;

#[test]
fn a_python_plugin_runs_through_the_bridge() {
    if !has_python() {
        eprintln!("skipped: no Python");
        return;
    }
    let root = scratch("python");
    install(&root, "split", SPLIT, "split.py", SPLIT_PY);
    let (found, broken) = discover(&root);
    assert!(broken.is_empty(), "{broken:?}");
    assert_eq!(found.len(), 1);
    let plugin = find(&root, "split").unwrap();
    let input_names = names(&["FSC-A", "SSC A"]);
    let values = [1.0, 10.0, 7.5, 0.25, f32::NAN, 2.0];
    let mut options = BTreeMap::new();
    options.insert("cut".to_owned(), "4".to_owned());
    let cancel = AtomicBool::new(false);
    let last = AtomicU64::new(0);
    let progress = |_step: u64, of: u64| last.store(of, Ordering::Relaxed);
    let control = Control {
        cancel: &cancel,
        progress: &progress,
    };
    let results = run(
        &plugin,
        Input {
            names: &input_names,
            values: &values,
        },
        &options,
        100,
        &root.join("work"),
        &control,
    )
    .unwrap();
    assert_eq!(results.outputs[0][..2], [1.0, 2.0]);
    assert_eq!(results.outputs[1][..2], [111.0, 107.75]);
    // NaN went in as NaN and came back as NaN.
    assert!(results.outputs[1][2].is_nan());
    assert_eq!(last.load(Ordering::Relaxed), 2);
    // The work folder is gone.
    assert_eq!(fs::read_dir(root.join("work")).unwrap().count(), 0);
}

#[test]
fn an_r_plugin_runs_through_the_bridge() {
    if !Command::new("Rscript")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        eprintln!("skipped: no R");
        return;
    }
    let root = scratch("r");
    install(
        &root,
        "double",
        r#"{"name":"Double","runtime":"r","entry":"double.R","outputs":[{"name":"Twice"}],
            "options":[{"name":"by","default":"2"}]}"#,
        "double.R",
        "source(Sys.getenv(\"FLOWGO_BRIDGE_R\"))\nx <- flowgo_input()\nflowgo_output(data.frame(Twice = x[[1]] * as.numeric(flowgo_option(\"by\"))))\n",
    );
    let plugin = find(&root, "double").unwrap();
    let results = run(
        &plugin,
        Input {
            names: &names(&["A"]),
            values: &[1.5, 3.0],
        },
        &BTreeMap::new(),
        1,
        &root.join("work"),
        &quiet(&NEVER),
    )
    .unwrap();
    assert_eq!(results.outputs, vec![vec![3.0, 6.0]]);
}

fn failing(name: &str, script: &str, timeout: Option<u64>) -> PluginError {
    let root = scratch(name);
    let manifest = format!(
        r#"{{"name":"Bad","runtime":"python","entry":"bad.py","outputs":[{{"name":"Out"}}]{}}}"#,
        timeout.map_or(String::new(), |t| format!(r#","timeout_seconds":{t}"#))
    );
    install(&root, "bad", &manifest, "bad.py", script);
    let plugin = find(&root, "bad").unwrap();
    run(
        &plugin,
        Input {
            names: &names(&["A"]),
            values: &[1.0, 2.0, 3.0],
        },
        &BTreeMap::new(),
        1,
        &root.join("work"),
        &quiet(&NEVER),
    )
    .unwrap_err()
}

#[test]
fn failures_are_reported_and_never_fatal() {
    if !has_python() {
        eprintln!("skipped: no Python");
        return;
    }
    let crash = failing(
        "crash",
        "import sys\nsys.stderr.write('out of luck')\nsys.exit(3)\n",
        None,
    );
    assert!(
        matches!(&crash, PluginError::Failed(m) if m.contains("code 3") && m.contains("out of luck")),
        "{crash}"
    );

    let raised = failing("raise", "raise ValueError('no clusters')\n", None);
    assert!(
        matches!(&raised, PluginError::Failed(m) if m.contains("no clusters")),
        "{raised}"
    );

    let silent = failing("silent", "pass\n", None);
    assert!(matches!(silent, PluginError::Output(_)), "{silent}");

    let short = failing(
        "short",
        "import flowgo_plugin as fg\nfg.write_output({'Out': [1, 2]})\n",
        None,
    );
    assert!(
        matches!(&short, PluginError::Output(m) if m.contains("2 rows")),
        "{short}"
    );

    let wrong = failing(
        "wrong",
        "import flowgo_plugin as fg\nfg.write_output({'Other': [1, 2, 3]})\n",
        None,
    );
    assert!(
        matches!(&wrong, PluginError::Output(m) if m.contains("\"Out\"")),
        "{wrong}"
    );

    let garbage = failing(
        "garbage",
        "import os\nopen(os.environ['FLOWGO_OUTPUT'], 'w').write('Out\\n1\\nzebra\\n3\\n')\n",
        None,
    );
    assert!(
        matches!(&garbage, PluginError::Output(m) if m.contains("row 2")),
        "{garbage}"
    );

    let started = Instant::now();
    let slow = failing("slow", "import time\ntime.sleep(30)\n", Some(1));
    assert!(
        matches!(&slow, PluginError::Failed(m) if m.contains("longer than 1 seconds")),
        "{slow}"
    );
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_run_stops_when_asked() {
    if !has_python() {
        eprintln!("skipped: no Python");
        return;
    }
    let root = scratch("cancel");
    install(
        &root,
        "hang",
        r#"{"name":"Hang","runtime":"python","entry":"hang.py","outputs":[{"name":"Out"}]}"#,
        "hang.py",
        "import time\nprint('progress 1 2', flush=True)\ntime.sleep(60)\n",
    );
    let plugin = find(&root, "hang").unwrap();
    let cancel = AtomicBool::new(false);
    // Asks once the plugin is running, and counts from there: finding and
    // starting Python has taken over 20 s on a fresh Windows CI machine.
    let asked = OnceLock::new();
    let stop = |_: u64, _: u64| {
        asked.get_or_init(Instant::now);
        cancel.store(true, Ordering::Relaxed);
    };
    let control = Control {
        cancel: &cancel,
        progress: &stop,
    };
    let error = run(
        &plugin,
        Input {
            names: &names(&["A"]),
            values: &[1.0],
        },
        &BTreeMap::new(),
        1,
        &root.join("work"),
        &control,
    )
    .unwrap_err();
    assert!(matches!(error, PluginError::Cancelled), "{error}");
    let asked = asked.get().expect("the plugin reported progress");
    assert!(asked.elapsed() < Duration::from_secs(20));
}

#[test]
fn broken_and_missing_plugins_are_named() {
    let root = scratch("broken");
    install(
        &root,
        "noentry",
        r#"{"name":"X","runtime":"python","entry":"x.py","outputs":[{"name":"O"}]}"#,
        "other.txt",
        "",
    );
    install(&root, "junk", "{not json", "x.py", "");
    let (found, broken) = discover(&root);
    assert_eq!(found.len(), 1);
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].id, "junk");
    let plugin = find(&root, "noentry").unwrap();
    let error = run(
        &plugin,
        Input {
            names: &names(&["A"]),
            values: &[1.0],
        },
        &BTreeMap::new(),
        1,
        &root.join("work"),
        &quiet(&NEVER),
    )
    .unwrap_err();
    assert!(
        matches!(&error, PluginError::Start(m) if m.contains("missing")),
        "{error}"
    );
    assert!(find(&root, "absent").is_err());
    assert!(discover(&root.join("nowhere")).0.is_empty());
}
