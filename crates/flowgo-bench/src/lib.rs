//! The benchmark harness for FlowGo's engine.
//!
//! [`scan`](scan::scan) reads every chosen parameter of every event of a set
//! of FCS files three ways and times each:
//!
//! 1. straight from the FCS files, without the cache,
//! 2. through an empty event cache, which builds the columns on first use,
//! 3. through the cache again, now that the columns are on disk.
//!
//! All three must produce the same checksum, which proves that the cache
//! holds exactly what the reader decodes. The report states the most memory
//! the budget granted and the most memory the operating system saw the
//! process hold, so "inside the budget" is checked from both sides.
//!
//! [`synth`] writes FCS files of any size, so the harness can run at scale
//! without lab data.
//!
//! ```text
//! cargo run --release -p flowgo-bench -- synth --out D:\bench\fcs --files 100 --events 1000000 --params 30
//! cargo run --release -p flowgo-bench -- scan --dir D:\bench\fcs --cache D:\bench\cache --budget 2G
//! ```

pub mod memory;
pub mod scan;
pub mod synth;
