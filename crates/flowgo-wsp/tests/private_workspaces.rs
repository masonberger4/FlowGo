//! Opens real FlowJo workspaces that are not in the repository, finds their
//! FCS files, evaluates every gate and statistic with the gating engine and
//! compares with the numbers FlowJo itself stored in the workspace.
//!
//! Lab data is private and never committed. With `FLOWGO_WSP` unset, the
//! test passes without doing anything.
//!
//! ```text
//! FLOWGO_WSP="Plate 1.wsp" FLOWGO_WSP_FCS="/data/plate1;/data/more" \
//!   cargo test --release -p flowgo-wsp --test private_workspaces -- --nocapture
//! ```
//!
//! `FLOWGO_WSP_FCS` lists folders, separated by `;`. Every file in them that
//! starts like an FCS file is offered, whatever it is called: the samples
//! are matched to files by what FlowJo copied out of them, not by name.
//!
//! A workspace that was not written by FlowJo stores no counts. For one,
//! `FLOWGO_WSP_EXPECTED` may name a CSV file with a
//! `sample_name_in_workspace` column and one `expected_<population>` column
//! per population (spaces as `_`), holding counts from an exact evaluation
//! of the same gates. FlowJo's grid makes its counts differ a little from
//! those, so the agreement is printed and only a gross difference fails:
//! fewer than 95 in 100 counts within 5%.
//!
//! The test fails if a sample's file is not found, if a file's parameters
//! are not the ones the workspace lists, if any count differs from FlowJo's,
//! or if any statistic differs by more than one part in a million. What the
//! engine cannot evaluate yet is counted, not failed. Only counts are
//! printed: no names, paths or keyword values.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;

use flowgo_comp::Unmixer;
use flowgo_fcs::FcsFile;
use flowgo_fcs::scale::flowjo_value;
use flowgo_gate::Columns;
use flowgo_wsp::{Binder, FileIdentity, Link, Sample, Workspace, read_file, read_keywords, relink};

const TOLERANCE: f64 = 1e-6;

#[derive(Default)]
struct Tally {
    linked: usize,
    copies: usize,
    populations: usize,
    counts_compared: usize,
    counts_equal: usize,
    statistics: usize,
    statistics_compared: usize,
    statistics_close: usize,
    worst: f64,
    /// Relative differences from the expected counts of an exact evaluation.
    expected: Vec<f64>,
    left_out: BTreeMap<String, usize>,
    problems: Vec<String>,
}

fn fcs_files(folders: &str) -> Vec<(PathBuf, FileIdentity)> {
    let mut found = Vec::new();
    for folder in folders.split(';').filter(|f| !f.is_empty()) {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)
            .unwrap_or_else(|e| panic!("cannot list a folder of FLOWGO_WSP_FCS: {e}"))
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| path.is_file())
            .collect();
        paths.sort();
        for path in paths {
            let mut magic = [0u8; 3];
            let is_fcs = File::open(&path)
                .and_then(|mut f| f.read_exact(&mut magic))
                .is_ok()
                && &magic == b"FCS";
            if !is_fcs {
                continue;
            }
            let Ok(file) = FcsFile::open(&path) else { continue };
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            if let Ok(identity) = FileIdentity::of_fcs(&file, name.as_deref()) {
                found.push((path, identity));
            }
        }
    }
    found
}

/// Loads the parameters a sample's gates use, in the order of `ids`: FCS
/// columns in FlowJo's units, and matrix results computed from them.
fn load(
    workspace: &Workspace,
    sample: &Sample,
    file: &FcsFile<File>,
    ids: &[usize],
) -> Result<Vec<Vec<f64>>, String> {
    let rescale = workspace.rescale_of(sample);
    let raw_count = file.parameters().len();
    let read = |params: &[usize]| -> Result<Vec<Vec<f64>>, String> {
        let columns = file.read_columns::<f64>(params).map_err(|e| e.to_string())?;
        Ok(columns
            .into_iter()
            .map(|c| c.into_iter().map(|v| flowjo_value(v, rescale)).collect())
            .collect())
    };
    let raw_ids: Vec<usize> = ids.iter().copied().filter(|&id| id < raw_count).collect();
    let mut raw = read(&raw_ids)?.into_iter();
    let mut derived: Option<(Unmixer, Vec<Vec<f64>>)> = None;
    let names = workspace.parameter_names(sample);
    let mut out = Vec::new();
    for &id in ids {
        if id < raw_count {
            out.push(raw.next().ok_or("a column went missing")?);
            continue;
        }
        if derived.is_none() {
            let matrix = workspace
                .matrix_of(sample)
                .ok_or("a matrix result without a matrix")?;
            let raw_names: Vec<&str> = file.parameters().iter().map(|p| p.name.as_str()).collect();
            let unmixer = Unmixer::new(matrix, &raw_names).map_err(|e| e.to_string())?;
            let inputs = read(unmixer.inputs())?;
            let refs: Vec<&[f64]> = inputs.iter().map(Vec::as_slice).collect();
            let results = unmixer.apply(&refs).map_err(|e| e.to_string())?;
            derived = Some((unmixer, results));
        }
        let (unmixer, results) = derived.as_ref().ok_or("no matrix results")?;
        let at = unmixer
            .output_index(&names[id])
            .ok_or("the matrix lacks a result a gate uses")?;
        out.push(results[at].clone());
    }
    Ok(out)
}

/// Counts expected of each population, by sample name and population name.
type Expected = HashMap<String, HashMap<String, f64>>;

/// Splits one line of a CSV file, with quoted fields.
fn csv_fields(line: &str) -> Vec<String> {
    let (mut fields, mut field, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    fields.push(field);
    fields
}

fn expected_counts(path: &str) -> Expected {
    let text = std::fs::read_to_string(path).expect("FLOWGO_WSP_EXPECTED reads");
    let mut lines = text.lines();
    let header = csv_fields(lines.next().unwrap_or_default());
    let name_at = header
        .iter()
        .position(|h| h == "sample_name_in_workspace")
        .expect("a sample_name_in_workspace column");
    let mut expected = Expected::new();
    for line in lines {
        let fields = csv_fields(line);
        let counts = expected.entry(fields[name_at].clone()).or_default();
        for (column, value) in header.iter().zip(&fields) {
            if let (Some(population), Ok(count)) = (column.strip_prefix("expected_"), value.parse::<f64>()) {
                counts.insert(population.to_owned(), count);
            }
        }
    }
    expected
}

fn check(
    workspace: &Workspace,
    sample: &Sample,
    path: &PathBuf,
    binder: &mut Binder,
    expected: &Expected,
    tally: &mut Tally,
) -> Result<(), String> {
    let file = FcsFile::open(path).map_err(|e| e.to_string())?;
    let in_file: Vec<&str> = file.parameters().iter().map(|p| p.name.as_str()).collect();
    let in_workspace: Vec<&str> = sample.file_parameters().iter().map(|p| &*p.name).collect();
    if in_file != in_workspace {
        return Err("the file's parameters are not the ones the workspace lists".into());
    }
    if sample.event_count.is_some_and(|n| n != file.event_count()) {
        return Err("the file's event count is not the sample's".into());
    }

    // Bind once to learn which parameters are used, then again against just
    // those, so that the columns can be held in order.
    let names = workspace.parameter_names(sample);
    let used = binder.bind(sample, &names).parameters;
    let compact: Vec<&str> = used.iter().map(|&id| names[id].as_str()).collect();
    let binding = binder.bind(sample, &compact);
    for note in &binding.notes {
        let why = note.rsplit(": ").next().unwrap_or(note).to_owned();
        *tally.left_out.entry(why).or_default() += 1;
    }

    let mut events = Columns::new(load(workspace, sample, &file, &used)?).map_err(|e| e.to_string())?;
    let evaluation = binding
        .tree
        .evaluate(&binding.scales, &mut events)
        .map_err(|e| e.to_string())?;
    tally.populations += sample.populations.len();
    for (node, id) in sample.populations.iter().zip(&binding.population_ids) {
        let wanted = expected
            .get(&sample.name)
            .and_then(|counts| counts.get(&node.name.replace(' ', "_")));
        if let (Some(&wanted), Some(count)) = (wanted, id.and_then(|id| evaluation.count(id))) {
            tally
                .expected
                .push((count as f64 - wanted).abs() / wanted.max(1.0));
        }
        let (Some(stored), Some(id)) = (node.count, id) else {
            continue;
        };
        tally.counts_compared += 1;
        if evaluation.count(*id) == Some(stored) {
            tally.counts_equal += 1;
        } else if tally.problems.len() < 10 {
            tally.problems.push(format!(
                "a count differs: FlowJo {stored}, FlowGo {:?}",
                evaluation.count(*id)
            ));
        }
    }

    let requests: Vec<_> = binding.statistics.iter().map(|s| s.request).collect();
    let values = evaluation
        .statistics(&binding.tree, &binding.scales, &mut events, &requests)
        .map_err(|e| e.to_string())?;
    tally.statistics += sample.statistics.len()
        + sample
            .populations
            .iter()
            .map(|p| p.statistics.len())
            .sum::<usize>();
    for (bound, value) in binding.statistics.iter().zip(values) {
        let def = match bound.population {
            Some(p) => &sample.populations[p].statistics[bound.index],
            None => &sample.statistics[bound.index],
        };
        let (Some(stored), Some(value)) = (def.value, value) else {
            continue;
        };
        tally.statistics_compared += 1;
        let error = if stored == value {
            0.0
        } else {
            ((value - stored) / stored).abs()
        };
        tally.worst = tally.worst.max(error);
        if error <= TOLERANCE {
            tally.statistics_close += 1;
        } else if tally.problems.len() < 10 {
            tally
                .problems
                .push(format!("a statistic differs: FlowJo {stored}, FlowGo {value}"));
        }
    }
    Ok(())
}

#[test]
fn flowjo_workspaces_reproduce_their_stored_numbers() {
    let Ok(workspace_path) = std::env::var("FLOWGO_WSP") else {
        eprintln!("FLOWGO_WSP is not set: nothing checked");
        return;
    };
    let workspace = read_file(&workspace_path).expect("the workspace reads");
    let files = fcs_files(&std::env::var("FLOWGO_WSP_FCS").expect("FLOWGO_WSP_FCS lists the FCS folders"));
    let identities: Vec<FileIdentity> = files.iter().map(|(_, identity)| identity.clone()).collect();
    let links = relink(&workspace.samples, &identities);

    let expected = std::env::var("FLOWGO_WSP_EXPECTED")
        .map(|path| expected_counts(&path))
        .unwrap_or_default();
    let mut tally = Tally::default();
    let mut binder = Binder::new();
    let (mut missing, mut ambiguous) = (0, 0);
    for (sample, link) in workspace.samples.iter().zip(&links) {
        match link {
            Link::Found { file, copies } => {
                tally.linked += 1;
                tally.copies += copies.len();
                if let Err(why) = check(
                    &workspace,
                    sample,
                    &files[*file].0,
                    &mut binder,
                    &expected,
                    &mut tally,
                ) {
                    tally.problems.push(why);
                }
            }
            Link::Ambiguous(_) => ambiguous += 1,
            Link::Missing => missing += 1,
        }
    }

    // The keywords the reader passed over are still in the file.
    let mut source = File::open(&workspace_path).unwrap();
    let mut keywords = 0;
    for sample in workspace.samples.iter().take(3) {
        let mut seen = 0;
        read_keywords(&mut source, sample, |_, _| seen += 1).unwrap();
        assert_eq!(seen, sample.keyword_count);
        keywords += seen;
    }

    eprintln!(
        "samples {}, FCS files offered {}, linked {} ({} extra copies), ambiguous {ambiguous}, missing {missing}",
        workspace.samples.len(),
        files.len(),
        tally.linked,
        tally.copies
    );
    eprintln!(
        "populations {}, counts compared {}, equal {}",
        tally.populations, tally.counts_compared, tally.counts_equal
    );
    eprintln!(
        "statistics {}, compared {}, within 1e-6 {}, worst {:.1e}",
        tally.statistics, tally.statistics_compared, tally.statistics_close, tally.worst
    );
    let within = |limit: f64| tally.expected.iter().filter(|d| **d <= limit).count();
    if !tally.expected.is_empty() {
        eprintln!(
            "against exact counts: compared {}, identical {}, within 0.5% {}, within 2% {}, within 5% {}, worst {:.1}%",
            tally.expected.len(),
            within(0.0),
            within(0.005),
            within(0.02),
            within(0.05),
            tally.expected.iter().fold(0.0f64, |a, b| a.max(*b)) * 100.0
        );
    }
    eprintln!("left out by reason: {:?}", tally.left_out);
    eprintln!("keywords re-read for the first samples: {keywords}");
    for problem in tally.problems.iter().take(10) {
        eprintln!("problem: {problem}");
    }
    assert_eq!(missing + ambiguous, 0, "every sample's file is found");
    assert!(tally.problems.is_empty(), "{} problems", tally.problems.len());
    assert_eq!(tally.counts_compared, tally.counts_equal);
    assert_eq!(tally.statistics_compared, tally.statistics_close);
    assert!(
        within(0.05) * 100 >= tally.expected.len() * 95,
        "counts are far from the expected ones"
    );
}
