//! Prints a digest of each FCS file named on the command line.
//!
//! ```text
//! cargo run --release --example fcs_digest -- [--mask standard|pow2|off] [--primary-text-only] FILE...
//! ```
//!
//! The output has the same format as `tools/reference/fcs_digest.py`, which
//! reads the same files with FlowIO. See `tools/reference/README.md`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

#[path = "../tests/common/digest.rs"]
mod digest;

use std::process::ExitCode;

use flowgo_fcs::{FcsFile, IntegerMask, ReadOptions};

fn main() -> ExitCode {
    let mut options = ReadOptions::default();
    let mut failed = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--mask" {
            options.integer_mask = match args.next().as_deref() {
                Some("standard") => IntegerMask::Standard,
                Some("pow2") => IntegerMask::PowerOfTwoRange,
                Some("off") => IntegerMask::Off,
                other => {
                    eprintln!("--mask takes standard, pow2 or off, not {other:?}");
                    return ExitCode::from(2);
                }
            };
            continue;
        }
        if arg == "--primary-text-only" {
            options.supplemental_text = false;
            continue;
        }
        println!("== {arg}");
        match FcsFile::open_with(&arg, &options).and_then(|f| {
            let text = digest::digest(&f)?;
            Ok((text, f.warnings().to_vec()))
        }) {
            Ok((text, warnings)) => {
                print!("{text}");
                for w in warnings {
                    eprintln!("{arg}: warning: {w}");
                }
            }
            Err(e) => {
                failed = true;
                println!("error {e}");
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
