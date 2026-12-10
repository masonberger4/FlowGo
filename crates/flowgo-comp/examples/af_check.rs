//! Measures what automatic autofluorescence removal does on real files.
//!
//! ```text
//! cargo run --release -p flowgo-comp --example af_check -- params FILE
//! cargo run --release -p flowgo-comp --example af_check -- scan FOLDER DETECTOR...
//! cargo run --release -p flowgo-comp --example af_check -- check \
//!     --train FILE,FILE,... \
//!     --stain LABEL=DETECTOR,POSITIVE_FILE,TOP_SHARE,NEGATIVE_FILE ... \
//!     --test NAME=FILE,FILE,... ... \
//!     [--max N] [--min-gain G] [--min-events N] [--limit N] [--sweep N,N,...]
//! ```
//!
//! `params` lists the fluorescence detectors of a file. `scan` prints, for
//! every file of a folder, its number of events and the median and 99th
//! percentile of the named detectors, which is enough to pick controls.
//!
//! `check` finds autofluorescence signatures in the `--train` files, which
//! hold unstained cells. It builds a spectral matrix from the `--stain`
//! controls: the signature of a stain is the median of the brightest
//! `TOP_SHARE` of the positive file in `DETECTOR`, minus the median of the
//! negative file. It then unmixes every `--test` file several ways and prints,
//! per group of test files, the median over the files of:
//!
//! * the spread of each stain (half the distance between the 16th and the
//!   84th percentile) and its median, which should both be near zero in
//!   cells that do not carry the stain;
//! * the root mean square of what the fit leaves of the raw values.
//!
//! The ways: no autofluorescence, one median signature as a row of the
//! matrix, one signature fitted per cell, all signatures as rows of the
//! matrix, the best one of all signatures per cell, and the best mix of
//! them per cell. `--sweep` repeats the last three for other numbers of
//! signatures.
//!
//! Events that the instrument flagged as saturated are left out everywhere.
//! The output names files, detectors and numbers only, never keyword
//! values.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use flowgo_comp::autofluor::{AF_INDEX_OUTPUT, AfFit, AfModel, AfOptions, AfUnmixer, UnstainedEvents};
use flowgo_comp::controls::{self, Autofluorescence, BuildOptions, StainControl};
use flowgo_comp::{EventMask, SpilloverMatrix, Unmixer};
use flowgo_fcs::FcsFile;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("params") if args.len() == 2 => params(Path::new(&args[1])),
        Some("scan") if args.len() >= 3 => scan(Path::new(&args[1]), &args[2..]),
        Some("check") => check(&args[1..]),
        _ => {
            eprintln!("usage: af_check params FILE | scan FOLDER DETECTOR... | check ...");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

/// The fluorescence detectors of a file: pulse areas named after a laser,
/// a number and a filter, like `B5 (575)-A`.
fn detectors(file: &FcsFile<std::fs::File>) -> Vec<String> {
    let spectral = |name: &str| {
        let Some((detector, filter)) = name.split_once(" (") else {
            return false;
        };
        let digits = detector.trim_start_matches(|c: char| c.is_ascii_uppercase());
        let lasers = detector.len() - digits.len();
        (1..=2).contains(&lasers)
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && filter
                .strip_suffix(")-A")
                .is_some_and(|nm| !nm.is_empty() && nm.bytes().all(|b| b.is_ascii_digit()))
    };
    file.parameters()
        .iter()
        .map(|p| p.name.clone())
        .filter(|name| spectral(name))
        .collect()
}

fn params(path: &Path) {
    let file = FcsFile::open(path).unwrap();
    let all = detectors(&file);
    println!(
        "{} parameters, {} fluorescence areas",
        file.parameters().len(),
        all.len()
    );
    println!("{}", all.join(" | "));
    let other: Vec<&str> = file
        .parameters()
        .iter()
        .map(|p| p.name.as_str())
        .filter(|name| !all.iter().any(|d| d == name) && !name.ends_with(")-H") && !name.ends_with(")-W"))
        .collect();
    println!("others: {}", other.join(" | "));
}

/// The events of a file that no detector saturated on, when the file has
/// the A8's `Saturated` parameter.
fn clean(file: &FcsFile<std::fs::File>) -> Option<EventMask> {
    let at = file.parameters().iter().position(|p| p.name == "Saturated")?;
    let flags = file.read_column::<f64>(at).unwrap();
    Some(EventMask::from_fn(flags.len() as u64, |event| {
        flags[event as usize] == 0.0
    }))
}

/// One file's values of the named detectors, one vector per detector,
/// without the saturated events.
fn read(path: &Path, names: &[String]) -> Vec<Vec<f64>> {
    let file = FcsFile::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mask = clean(&file);
    names
        .iter()
        .map(|name| {
            let at = file
                .parameters()
                .iter()
                .position(|p| p.name == *name)
                .unwrap_or_else(|| panic!("{} has no {name}", path.display()));
            let column = file.read_column::<f64>(at).unwrap();
            match &mask {
                Some(mask) => column
                    .iter()
                    .enumerate()
                    .filter(|(event, _)| mask.contains(*event as u64))
                    .map(|(_, v)| *v)
                    .collect(),
                None => column,
            }
        })
        .collect()
}

fn percentile(values: &[f64], share: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[((sorted.len() - 1) as f64 * share).round() as usize]
}

fn median(values: &[f64]) -> f64 {
    percentile(values, 0.5)
}

fn short(path: &Path) -> String {
    let name = path.file_name().unwrap().to_string_lossy();
    name.split('-').next().unwrap_or(&name).to_string()
}

fn scan(folder: &Path, names: &[String]) {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "fcs"))
        .collect();
    paths.sort();
    for path in paths {
        let columns = read(&path, names);
        let mut line = format!("{} {}", short(&path), columns[0].len());
        for column in &columns {
            line.push_str(&format!(" {:.0}/{:.0}", median(column), percentile(column, 0.99)));
        }
        println!("{line}");
    }
}

struct Stain {
    label: String,
    detector: String,
    positive: PathBuf,
    top: f64,
    negative: PathBuf,
}

/// The result of unmixing one file one way.
struct Outcome {
    /// Per stain: spread, median.
    stains: Vec<(f64, f64)>,
    residual: f64,
    /// The share of events that got each index, 0 first, and then the mean
    /// number of signatures in use per event.
    indexes: Vec<f64>,
}

fn spread(values: &[f64]) -> f64 {
    (percentile(values, 0.8413) - percentile(values, 0.1587)) / 2.0
}

/// The root mean square, over events and detectors, of what is left of the
/// raw values after taking out `amounts[i] * signatures[i]`.
fn residual(raw: &[Vec<f64>], signatures: &[&[f64]], amounts: &[&[f64]]) -> f64 {
    let (m, events) = (raw.len(), raw[0].len());
    let mut total = 0.0;
    for (j, column) in raw.iter().enumerate() {
        for (event, value) in column.iter().enumerate() {
            let fitted: f64 = signatures.iter().zip(amounts).map(|(s, a)| s[j] * a[event]).sum();
            total += (value - fitted).powi(2);
        }
    }
    (total / (m * events) as f64).sqrt()
}

fn by_rows(raw: &[Vec<f64>], matrix: &SpilloverMatrix, names: &[&str], stains: usize) -> Outcome {
    let unmixer = Unmixer::new(matrix, names).unwrap();
    let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
    let out = unmixer.apply(&columns).unwrap();
    let signatures: Vec<&[f64]> = (0..matrix.outputs().len())
        .map(|i| matrix.row(i).unwrap())
        .collect();
    let amounts: Vec<&[f64]> = out.iter().map(Vec::as_slice).collect();
    Outcome {
        stains: out[..stains].iter().map(|v| (spread(v), median(v))).collect(),
        residual: residual(raw, &signatures, &amounts),
        indexes: Vec::new(),
    }
}

fn per_cell(
    raw: &[Vec<f64>],
    matrix: &SpilloverMatrix,
    model: &AfModel,
    names: &[&str],
    fit: AfFit,
) -> Outcome {
    let unmixer = AfUnmixer::new(matrix, model, names).unwrap().with_fit(fit);
    let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
    let out = unmixer.apply(&columns).unwrap();
    let per_signature = unmixer.signature_amounts(&columns).unwrap();
    let stains = matrix.outputs().len();
    let events = raw[0].len();
    // What is left of the raw values, worked out here from the amounts.
    let mut signatures: Vec<&[f64]> = (0..stains).map(|i| matrix.row(i).unwrap()).collect();
    for label in unmixer.signature_labels() {
        let signature = model.signatures().iter().find(|s| s.label == *label).unwrap();
        signatures.push(&signature.signal);
    }
    let amounts: Vec<&[f64]> = out[..stains]
        .iter()
        .chain(&per_signature)
        .map(Vec::as_slice)
        .collect();
    let index = &out[unmixer.output_index(AF_INDEX_OUTPUT).unwrap()];
    let mut indexes = vec![0.0; model.signatures().len() + 1];
    for value in index {
        indexes[*value as usize] += 1.0 / events as f64;
    }
    let used: f64 = (0..events)
        .map(|event| per_signature.iter().filter(|a| a[event] > 0.0).count() as f64)
        .sum::<f64>()
        / events as f64;
    indexes.push(used);
    Outcome {
        stains: out[..stains].iter().map(|v| (spread(v), median(v))).collect(),
        residual: residual(raw, &signatures, &amounts),
        indexes,
    }
}

fn report(way: &str, outcomes: &[Outcome]) {
    let stains = outcomes[0].stains.len();
    let mut line = format!("  {way:<22}");
    for stain in 0..stains {
        let spreads: Vec<f64> = outcomes.iter().map(|o| o.stains[stain].0).collect();
        let medians: Vec<f64> = outcomes.iter().map(|o| o.stains[stain].1.abs()).collect();
        line.push_str(&format!(
            " spread {:>7.1} (worst {:>7.1}) |median| {:>7.1}  ",
            median(&spreads),
            percentile(&spreads, 1.0),
            median(&medians)
        ));
    }
    let residuals: Vec<f64> = outcomes.iter().map(|o| o.residual).collect();
    line.push_str(&format!(" residual {:>7.2}", median(&residuals)));
    println!("{line}");
}

fn check(args: &[String]) {
    let mut train: Vec<PathBuf> = Vec::new();
    let mut stains: Vec<Stain> = Vec::new();
    let mut tests: Vec<(String, Vec<PathBuf>)> = Vec::new();
    let mut options = AfOptions::default();
    let mut limit = UnstainedEvents::DEFAULT_LIMIT;
    let mut sweep: Vec<usize> = Vec::new();
    let mut at = 0;
    let files = |list: &str| -> Vec<PathBuf> { list.split(',').map(PathBuf::from).collect() };
    while at < args.len() {
        let value = args
            .get(at + 1)
            .unwrap_or_else(|| panic!("{} needs a value", args[at]));
        match args[at].as_str() {
            "--train" => train = files(value),
            "--stain" => {
                let (label, rest) = value.split_once('=').unwrap();
                let parts: Vec<&str> = rest.split(',').collect();
                stains.push(Stain {
                    label: label.into(),
                    detector: parts[0].into(),
                    positive: parts[1].into(),
                    top: parts[2].parse().unwrap(),
                    negative: parts[3].into(),
                });
            }
            "--test" => {
                let (name, list) = value.split_once('=').unwrap();
                tests.push((name.into(), files(list)));
            }
            "--max" => options.max_signatures = value.parse().unwrap(),
            "--min-gain" => options.min_gain = value.parse().unwrap(),
            "--min-events" => options.min_events = value.parse().unwrap(),
            "--limit" => limit = value.parse().unwrap(),
            "--sweep" => sweep = value.split(',').map(|v| v.parse().unwrap()).collect(),
            other => panic!("unknown argument {other:?}"),
        }
        at += 2;
    }

    let first = FcsFile::open(&train[0]).unwrap();
    let names = detectors(&first);
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    println!("{} detectors, {} training files", names.len(), train.len());

    // The unstained cells, and the classic single signature: their median.
    let mut unstained = UnstainedEvents::new(&names).unwrap().with_limit(limit);
    for path in &train {
        let file = FcsFile::open(path).unwrap();
        unstained.push_file(&file, clean(&file).as_ref()).unwrap();
    }
    let median_signal: Vec<f64> = (0..names.len())
        .map(|j| {
            let column: Vec<f64> = (0..unstained.len())
                .map(|i| unstained.event(i).unwrap()[j])
                .collect();
            median(&column)
        })
        .collect();
    println!("{} unstained events", unstained.len());

    // The stains.
    let controls: Vec<StainControl> = stains
        .iter()
        .map(|stain| {
            let primary = names.iter().position(|n| *n == stain.detector).unwrap();
            let positive = read(&stain.positive, &names);
            let cut = percentile(&positive[primary], 1.0 - stain.top);
            let bright: Vec<usize> = (0..positive[primary].len())
                .filter(|event| positive[primary][*event] >= cut)
                .collect();
            let negative = read(&stain.negative, &names);
            println!(
                "stain {}: {} bright events of {}, cut {:.0}",
                stain.label,
                bright.len(),
                positive[primary].len(),
                cut
            );
            StainControl {
                label: stain.label.clone(),
                primary: Some(primary),
                positive: positive
                    .iter()
                    .map(|column| median(&bright.iter().map(|event| column[*event]).collect::<Vec<_>>()))
                    .collect(),
                negative: negative.iter().map(|column| median(column)).collect(),
            }
        })
        .collect();
    let build = |rows: &[Autofluorescence]| {
        controls::build_spectral("check", &names, &controls, rows, BuildOptions::default()).unwrap()
    };
    let plain = build(&[]);
    let with_median = build(&[Autofluorescence {
        label: "AF".into(),
        signal: median_signal,
    }]);

    let model_of = |max: usize| {
        let started = std::time::Instant::now();
        let model = AfModel::discover(
            &unstained,
            &AfOptions {
                max_signatures: max,
                ..options
            },
        )
        .unwrap();
        let sizes: Vec<String> = model.signatures().iter().map(|s| s.events.to_string()).collect();
        println!(
            "up to {max}: {} signatures in {:.2} s, explained {:.5}, events {}",
            model.signatures().len(),
            started.elapsed().as_secs_f64(),
            model.explained().unwrap(),
            sizes.join(" ")
        );
        model
    };
    let one = model_of(1);
    let chosen = model_of(options.max_signatures);
    let swept: Vec<AfModel> = sweep.iter().map(|max| model_of(*max)).collect();

    for (name, paths) in &tests {
        println!("{name}: {} files", paths.len());
        let raws: Vec<Vec<Vec<f64>>> = paths.iter().map(|path| read(path, &names)).collect();
        let n = controls.len();
        let over = |way: &dyn Fn(&[Vec<f64>]) -> Outcome| -> Vec<Outcome> {
            raws.iter().map(|raw| way(raw)).collect()
        };
        report(
            "no autofluorescence",
            &over(&|raw| by_rows(raw, &plain, &name_refs, n)),
        );
        report(
            "median as a row",
            &over(&|raw| by_rows(raw, &with_median, &name_refs, n)),
        );
        report(
            "1 signature per cell",
            &over(&|raw| per_cell(raw, &plain, &one, &name_refs, AfFit::One)),
        );
        for model in std::iter::once(&chosen).chain(&swept) {
            let k = model.signatures().len();
            if k < names.len() - n {
                let as_rows = build(&model.rows());
                report(
                    &format!("{k} as rows"),
                    &over(&|raw| by_rows(raw, &as_rows, &name_refs, n)),
                );
            }
            report(
                &format!("one of {k} per cell"),
                &over(&|raw| per_cell(raw, &plain, model, &name_refs, AfFit::One)),
            );
            let outcomes = over(&|raw| per_cell(raw, &plain, model, &name_refs, AfFit::Mix));
            report(&format!("mix of {k} per cell"), &outcomes);
            let mean =
                |index: usize| outcomes.iter().map(|o| o.indexes[index]).sum::<f64>() / outcomes.len() as f64;
            let shares: Vec<String> = (0..=k)
                .map(|index| format!("{:.0}", 100.0 * mean(index)))
                .collect();
            println!(
                "    mix: {:.2} signatures in use per event; percent of events by largest, from none: {}",
                mean(k + 1),
                shares.join(" ")
            );
        }
    }
}
