# FlowGo

A flow cytometry analysis app for Windows 11, built so that it does not crash
and does not run out of memory on large, multi-plate experiments.

The engine is written in Rust. The desktop shell (Tauri) and the interface
(TypeScript) come in later phases.

## Status

Phase 1, part A: the FCS reader.

| Crate | What it does |
|---|---|
| [`crates/flowgo-fcs`](crates/flowgo-fcs) | Reads FCS 2.0, 3.0, 3.1 and 3.2 list-mode files. Never panics on bad input, keeps long keyword values on disk until asked for, and reads events in bounded blocks. |

The reader has been checked value for value against the open-source reader
FlowIO on BD FACSDiscover A8 (FCS 3.2, mixed data types), Bio-Rad ZE5
(FCS 3.1, 32-bit integers) and BD LSRFortessa (FCS 3.0, big-endian) files.

## Build and test

Rust is pinned in `rust-toolchain.toml`.

```sh
cargo test --workspace          # unit, dialect, golden and robustness tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

Check real files that are not in the repository:

```sh
FLOWGO_SAMPLE_MANIFEST=/path/to/manifest.csv \
  cargo test --release --test private_samples -- --nocapture
FLOWGO_SAMPLE_DIR=/path/to/folder \
  cargo test --release --test private_samples -- --nocapture
```

Compare with the reference reader, value for value (see
[`tools/reference`](tools/reference/README.md)):

```sh
python tools/reference/compare.py --manifest /path/to/manifest.csv
```

Fuzz the reader (needs the nightly toolchain and `cargo install cargo-fuzz`):

```sh
cargo run --example fuzz_seeds -- crates/flowgo-fcs/fuzz/corpus/read_fcs
cd crates/flowgo-fcs && cargo +nightly fuzz run read_fcs -- -max_total_time=300 -max_len=16384
```

## Lab data stays out of this repository

FCS files, FlowJo workspaces and table exports from the lab are private.
`.gitignore` blocks `.fcs`, `.wsp` and `.xls` files everywhere except the
public fixtures in `crates/flowgo-fcs/tests/data/public/`. Do not commit
digests, logs or screenshots made from private files either: keywords can
carry operator names, project names and instrument serial numbers.
