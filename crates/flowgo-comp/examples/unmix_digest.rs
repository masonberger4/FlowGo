//! Unmixes every sample of a FlowJo workspace and prints a digest of each
//! result.
//!
//! ```text
//! cargo run --release -p flowgo-comp --example unmix_digest -- \
//!     --wsp WORKSPACE.wsp --fcs-dir FOLDER [--cache FOLDER] [--narrow]
//! ```
//!
//! For each sample of the workspace that holds a matrix, the FCS file its
//! `DataSet` names is looked up in `--fcs-dir` by file name and unmixed
//! through the event cache. One line is printed per result:
//!
//! ```text
//! file  result  events  sum  sum of absolute values  smallest  largest  first  middle  last
//! ```
//!
//! `tools/reference/unmix_reference.py` prints the same lines from an
//! independent least-squares solver and compares the two. The output names
//! files and parameters only, never keyword values. `--narrow` stores the
//! results as 32-bit floats, as FlowGo does by default, instead of 64-bit.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use flowgo_cache::{CacheConfig, EventCache, MemoryBudget, SourceId, ValueType};
use flowgo_comp::{Unmixer, flowjo};
use flowgo_fcs::FcsFile;

fn main() -> ExitCode {
    let mut wsp = None;
    let mut fcs_dir = None;
    let mut cache_dir = None;
    let mut value_type = ValueType::F64;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--wsp" => wsp = args.next().map(PathBuf::from),
            "--fcs-dir" => fcs_dir = args.next().map(PathBuf::from),
            "--cache" => cache_dir = args.next().map(PathBuf::from),
            "--narrow" => value_type = ValueType::F32,
            other => {
                eprintln!("unknown argument {other:?}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(wsp), Some(fcs_dir)) = (wsp, fcs_dir) else {
        eprintln!("usage: unmix_digest --wsp WORKSPACE.wsp --fcs-dir FOLDER [--cache FOLDER] [--narrow]");
        return ExitCode::from(2);
    };
    let temporary = cache_dir.is_none();
    let cache_dir = cache_dir
        .unwrap_or_else(|| std::env::temp_dir().join(format!("flowgo-unmix-digest-{}", std::process::id())));

    let started = Instant::now();
    let text = std::fs::read_to_string(&wsp).expect("read the workspace");
    let budget = MemoryBudget::default();
    let cache = EventCache::open(&cache_dir, CacheConfig::default(), &budget).expect("open the cache");
    let (mut samples, mut results, mut failed) = (0u32, 0u32, 0u32);
    let mut at = 0;
    while let Some(found) = text[at..].find("<Sample>") {
        let start = at + found;
        let end = text[start..].find("</Sample>").map_or(text.len(), |e| start + e);
        at = end;
        let sample = &text[start..end];
        let (Some(name), Some((from, to))) = (data_set_name(sample), flowjo::next_element(sample, 0)) else {
            continue;
        };
        samples += 1;
        match digest(&cache, &fcs_dir.join(&name), &sample[from..to], value_type) {
            Ok(lines) => {
                results += lines.len() as u32;
                lines.iter().for_each(|line| println!("{name}\t{line}"));
            }
            Err(error) => {
                failed += 1;
                println!("{name}\terror\t{error}");
            }
        }
    }
    eprintln!(
        "{samples} samples with a matrix, {results} results, {failed} failed, {:.1} s, peak memory budget use {} MiB",
        started.elapsed().as_secs_f64(),
        budget.stats().peak >> 20
    );
    drop(cache);
    if temporary {
        let _ = std::fs::remove_dir_all(&cache_dir);
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The file name in the sample's `DataSet` address.
fn data_set_name(sample: &str) -> Option<String> {
    let from = sample.find("<DataSet ")?;
    let uri = sample[from..].split("uri=\"").nth(1)?.split('"').next()?;
    let name = uri.rsplit(['/', '\\']).next()?;
    // Addresses are percent-encoded: "%20" is a space.
    let mut out = Vec::new();
    let bytes = name.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| name.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn digest(
    cache: &EventCache,
    path: &Path,
    matrix_xml: &str,
    value_type: ValueType,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let matrix = flowjo::read_matrix(matrix_xml)?;
    let file = FcsFile::open(path)?;
    let source = SourceId::of(&file)?;
    let unmixer = Unmixer::for_file(&matrix, &file)?;
    let columns = unmixer.columns_as(cache, &file, source, value_type)?;
    let mut lines = Vec::new();
    let mut values = Vec::new();
    for (name, column) in unmixer.output_names().iter().zip(&columns) {
        values.clear();
        column.read_into(0..column.len(), &mut values)?;
        let sum: f64 = values.iter().sum();
        let sum_abs: f64 = values.iter().map(|v| v.abs()).sum();
        let smallest = values.iter().copied().fold(f64::INFINITY, f64::min);
        let largest = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let pick = |at: usize| values.get(at).copied().unwrap_or(f64::NAN);
        lines.push(format!(
            "{name}\t{}\t{sum:.17e}\t{sum_abs:.17e}\t{smallest:.17e}\t{largest:.17e}\t{:.17e}\t{:.17e}\t{:.17e}",
            values.len(),
            pick(0),
            pick(values.len() / 2),
            pick(values.len().saturating_sub(1)),
        ));
    }
    Ok(lines)
}
