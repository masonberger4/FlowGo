//! Writes a seed corpus for the fuzzer: one small valid file per dialect.
//!
//! ```text
//! cargo run --example fuzz_seeds -- crates/flowgo-fcs/fuzz/corpus/read_fcs
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(dir) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: fuzz_seeds <output directory>");
        return ExitCode::from(2);
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("{}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    // The fuzzer works best from small inputs.
    for (i, seed) in common::seeds()
        .iter()
        .filter(|s| s.len() <= 16 * 1024)
        .enumerate()
    {
        let path = dir.join(format!("seed-{i}.fcs"));
        if let Err(e) = std::fs::write(&path, seed) {
            eprintln!("{}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
