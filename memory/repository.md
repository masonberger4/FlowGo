# Repository layout and commands

- Cargo workspace, members `crates/*`. Rust is pinned in `rust-toolchain.toml`, edition 2024. The workspace forbids unsafe code; flowgo-cache (`src/map.rs`, memory mapping) and flowgo-bench (`src/memory.rs`, Windows peak memory) each allow it in that one file.
- Commands: `cargo test --workspace`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --all --check`.
- Private real files: `FLOWGO_SAMPLE_MANIFEST=<csv>` or `FLOWGO_SAMPLE_DIR=<folder>` with `cargo test --release --test private_samples -- --nocapture`. Value-for-value check against FlowIO: `python tools/reference/compare.py --manifest <csv>`. Fuzz: in crates/flowgo-fcs, `cargo +nightly fuzz run read_fcs`.
- CI: `ci.yml` has three jobs (Linux Rust; interface unit and browser tests on Linux; Windows tests and app build), and on main a fourth that publishes the installer ([app-updates](app-updates.md)). `fuzz.yml` runs when the reader changes, weekly and on demand.
- Test data in the repository is public only: six FCS files from the fcsparser 0.2.8 test suite (MIT) in `crates/flowgo-fcs/tests/data/public/`, reference digests in `tests/data/golden/`. `.gitignore` blocks lab file types everywhere else.
- Windows type-check from Linux: `rustup target add x86_64-pc-windows-msvc`, then `cargo check -p CRATE --all-targets --target x86_64-pc-windows-msvc`, one crate at a time, because the bundled SQLite build fails in a whole-workspace check. flowgo-desktop must be excluded.
- The app's rows in README.md sit in their own section, "The app".
