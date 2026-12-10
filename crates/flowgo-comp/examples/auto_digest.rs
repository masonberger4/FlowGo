//! Runs automatic compensation on control files and prints what it found.
//!
//! ```text
//! cargo run --release -p flowgo-comp --example auto_digest -- \
//!     --control NAME=FILE.fcs [--control NAME=FILE.fcs ...] [--unstained NAME]
//!     [--internal] [--no-scatter-gate] [--no-match] [--compensation] [--cache FOLDER]
//! ```
//!
//! Every `--control` is a single-stain or unstained control. `--unstained`
//! says which one is unstained; without it the names and the events decide.
//! The output is tab-separated:
//!
//! ```text
//! detectors  name ...
//! control    name  role  peak detector  gated events  threshold  stained events  unstained events
//! medians    name  one median per detector            (unstained controls)
//! positive   name  one median per detector            (stained controls)
//! negative   name  one median per detector            (stained controls)
//! matrix     row   one coefficient per column
//! ```
//!
//! `tools/reference/autocomp_reference.py` works the same numbers out with
//! numpy and compares. The output names controls as given on the command
//! line and detectors only, never keyword values.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::path::PathBuf;
use std::process::ExitCode;

use flowgo_cache::{CacheConfig, EventCache, MemoryBudget, SourceId};
use flowgo_comp::auto::{self, AutoOptions, Channels, Control, Negative, Outcome, Role};
use flowgo_comp::controls::BuildOptions;
use flowgo_fcs::FcsFile;

fn row(values: &[f64]) -> String {
    values.iter().map(f64::to_string).collect::<Vec<_>>().join("\t")
}

fn main() -> ExitCode {
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    let (mut unstained, mut cache_dir) = (None, None);
    let mut options = AutoOptions::default();
    let mut compensation = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--control" => match args.next().as_deref().and_then(|entry| entry.split_once('=')) {
                Some((name, path)) => entries.push((name.to_string(), PathBuf::from(path))),
                None => {
                    eprintln!("--control takes NAME=FILE");
                    return ExitCode::from(2);
                }
            },
            "--unstained" => unstained = args.next(),
            "--cache" => cache_dir = args.next().map(PathBuf::from),
            "--internal" => options.negative = Negative::Internal,
            "--no-scatter-gate" => options.scatter_gate = false,
            "--no-match" => options.match_scatter = false,
            "--compensation" => compensation = true,
            other => {
                eprintln!("unknown argument {other:?}");
                return ExitCode::from(2);
            }
        }
    }
    if entries.is_empty() {
        eprintln!(
            "usage: auto_digest --control NAME=FILE.fcs [--control ...] [--unstained NAME] [--compensation]"
        );
        return ExitCode::from(2);
    }
    let temporary = cache_dir.is_none();
    let cache_dir = cache_dir
        .unwrap_or_else(|| std::env::temp_dir().join(format!("flowgo-auto-digest-{}", std::process::id())));
    let budget = MemoryBudget::default();
    let cache = EventCache::open(&cache_dir, CacheConfig::default(), &budget).expect("open the cache");

    let mut detectors = Vec::new();
    let mut controls = Vec::new();
    for (name, path) in &entries {
        let file = FcsFile::open(path).expect("open the control");
        let source = SourceId::of(&file).expect("identify the control");
        let found = Channels::of(&file).detectors_of(&file);
        if detectors.is_empty() {
            detectors = found;
        } else if detectors != found {
            eprintln!("control {name:?} does not have the detectors of the first control");
            return ExitCode::from(1);
        }
        let mut control = Control::open(&cache, &file, source, name.clone()).expect("read the control");
        if unstained.as_deref() == Some(name.as_str()) {
            control.role = Role::Unstained;
        }
        controls.push(control);
    }

    let found = auto::analyze(&detectors, &controls, &options).expect("analyze the controls");
    let names: Vec<&str> = detectors.iter().map(|d| d.name.as_str()).collect();
    println!("detectors\t{}", names.join("\t"));
    for control in &found.controls {
        match &control.outcome {
            Outcome::Unstained { medians } => {
                println!(
                    "control\t{}\tunstained\t-\t{}\t-\t-\t-",
                    control.name,
                    control.gated.count()
                );
                println!("medians\t{}\t{}", control.name, row(medians));
            }
            Outcome::Stain(stain) => {
                println!(
                    "control\t{}\tstain\t{}\t{}\t{}\t{}\t{}",
                    control.name,
                    stain.primary,
                    control.gated.count(),
                    stain.threshold,
                    stain.positive.count(),
                    stain.negative.count()
                );
                println!("positive\t{}\t{}", control.name, row(&stain.positive_medians));
                println!("negative\t{}\t{}", control.name, row(&stain.negative_medians));
            }
            Outcome::Failed(_) => {
                println!(
                    "control\t{}\tfailed\t-\t{}\t-\t-\t-",
                    control.name,
                    control.gated.count()
                );
            }
        }
        for notice in &control.notices {
            eprintln!("{}: {notice}", control.name);
        }
        if let Outcome::Failed(problem) = &control.outcome {
            eprintln!("{}: {problem}", control.name);
        }
    }
    if found.stained().next().is_some() {
        let matrix = if compensation {
            found.compensation("auto", BuildOptions::default())
        } else {
            found.spectral("auto", &[], BuildOptions::default())
        }
        .expect("build the matrix");
        let columns = matrix.detectors().len();
        for (at, values) in matrix.values().chunks(columns).enumerate() {
            let label = matrix.outputs()[at].label.clone().unwrap_or_default();
            println!("matrix\t{label}\t{}", row(values));
        }
    }
    drop(controls);
    drop(cache);
    if temporary {
        let _ = std::fs::remove_dir_all(&cache_dir);
    }
    ExitCode::SUCCESS
}
