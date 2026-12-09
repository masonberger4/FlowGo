//! Damaged input must produce errors, never a panic, a hang or a huge
//! allocation.
//!
//! This is a deterministic mutation test that runs on the stable toolchain in
//! every CI run. The coverage-guided fuzz target in `fuzz/` goes deeper and
//! is run separately.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{Rng, exercise, seeds};

fn mutate(seed: &[u8], rng: &mut Rng) -> Vec<u8> {
    const INTERESTING: &[&[u8]] = &[
        b"0",
        b"1",
        b"99999999",
        b"18446744073709551615",
        b"-1",
        b"*",
        b"$PAR",
        b"$TOT",
        b"$BEGINDATA",
        b"$ENDDATA",
        b"$BEGINSTEXT",
        b"$NEXTDATA",
        b"$P1B",
        b"$P1DATATYPE",
        b"$BYTEORD",
        b"4,3,2,1",
        b"3,4,1,2",
        b"I",
        b"D",
        b"A",
        b"64",
        b"8",
        b"1e308",
        b"nan",
        b"//",
        b"\r\r",
        b"        ",
    ];
    let mut out = seed.to_vec();
    for _ in 0..1 + rng.below(4) {
        if out.is_empty() {
            break;
        }
        // Most damage goes to HEADER and TEXT, where the parser's decisions are made.
        let span = if rng.below(4) == 0 {
            out.len()
        } else {
            out.len().min(2048)
        };
        let at = rng.below(span);
        match rng.below(7) {
            0 => out[at] = rng.next() as u8,
            1 => out[at] ^= 1 << rng.below(8),
            2 => out.truncate(at),
            3 => {
                let piece = INTERESTING[rng.below(INTERESTING.len())];
                let end = (at + piece.len()).min(out.len());
                out[at..end].copy_from_slice(&piece[..end - at]);
            }
            4 => {
                let piece = INTERESTING[rng.below(INTERESTING.len())];
                out.splice(at..at, piece.iter().copied());
            }
            5 => {
                let end = (at + 1 + rng.below(16)).min(out.len());
                out.drain(at..end);
            }
            _ => {
                let end = (at + 1 + rng.below(32)).min(out.len());
                let chunk = out[at..end].to_vec();
                let to = rng.below(out.len());
                out.splice(to..to, chunk);
            }
        }
    }
    out
}

#[test]
fn mutated_files_never_panic() {
    let rounds: usize = std::env::var("FLOWGO_MUTATION_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4000);
    let mut rng = Rng(0x00C0_FFEE);
    for seed in seeds() {
        exercise(&seed);
        for _ in 0..rounds {
            exercise(&mutate(&seed, &mut rng));
        }
    }
}

#[test]
fn every_prefix_of_a_file_is_handled() {
    let seed = &seeds()[1];
    for len in 0..seed.len().min(1500) {
        exercise(&seed[..len]);
    }
}
