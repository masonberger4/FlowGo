//! The place FlowGo's event data lives: a columnar cache on disk, read
//! through a fixed memory budget.
//!
//! An FCS file stores events row by row, so reading two parameters of a
//! 120-parameter file means reading all 120. The [`EventCache`] copies the
//! parameters that are actually used into column files on a drive the user
//! chooses. A plot of two parameters then touches two columns.
//!
//! The [`MemoryBudget`] is the single owner of the engine's memory. Column
//! values enter memory one [`Window`] at a time, each charged to the budget.
//! When the budget is full it drops the windows that were used longest ago,
//! and it never grants more than its limit. The default limit is 2 GiB,
//! whatever the size of the experiment.
//!
//! # Example
//!
//! ```no_run
//! use flowgo_cache::{CacheConfig, EventCache, MemoryBudget, SourceId, Values};
//! use flowgo_fcs::FcsFile;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let budget = MemoryBudget::default(); // 2 GiB
//! let cache = EventCache::open("D:/flowgo-cache", CacheConfig::default(), &budget)?;
//!
//! let file = FcsFile::open("A01-Sample_001.fcs")?;
//! let source = SourceId::of(&file)?;
//!
//! // Built on first use, in one pass over the file. Found on disk after that.
//! let columns = cache.columns(&file, source, &[0, 3])?;
//!
//! let mut largest = f64::MIN;
//! for window in columns[0].windows() {
//!     match window?.values() {
//!         Values::F32(values) => values.iter().for_each(|v| largest = largest.max(f64::from(*v))),
//!         Values::F64(values) => values.iter().for_each(|v| largest = largest.max(*v)),
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # What the cache promises
//!
//! * **Exact values.** A column holds what the FCS reader decodes, bit for
//!   bit. It is stored as `f32` when that is exact for the parameter (32-bit
//!   floats, integers up to 2^24) and as `f64` otherwise (Bio-Rad ZE5 32-bit
//!   integers, 64-bit floats).
//! * **No stale values.** Columns are filed under a [`SourceId`] computed
//!   from the FCS file's content, so a file that changes gets new columns,
//!   and a file that is moved or copied keeps its columns.
//! * **No torn files.** A pack is written under a temporary name, flushed,
//!   and renamed. A pack that fails its checks is deleted and built again.
//! * **A size cap on disk.** The least recently used packs are deleted to
//!   stay under [`CacheConfig::max_disk_bytes`]. The cache can also be
//!   deleted by hand while FlowGo is closed.
//!
//! # Memory mapping
//!
//! Windows of 1 MiB and more are memory-mapped by default, so the system
//! loads only the pages that are touched and nothing is copied. Smaller
//! windows, such as the 40 KB columns of a 10,000-event file, are read,
//! because mapping costs a fixed amount per window that threads cannot pay
//! in parallel. Mapping is the only `unsafe` code in the engine, and
//! `src/map.rs` states why it is sound. [`Access::Read`] reads every window
//! instead, for a cache on a drive that can disappear.
//!
//! # Using several windows at once
//!
//! A thread that holds one window while it asks for another can be made to
//! wait by other threads doing the same, up to
//! [`CacheConfig::budget_wait`], after which the request fails with
//! [`CacheError::Budget`]. With the default budget and window size this
//! needs hundreds of windows held at once. Code that reads several columns
//! together should hold one window per column and let go of them before
//! moving to the next window index.

pub mod budget;
mod column;
mod error;
mod format;
mod map;
pub mod pool;
mod source;
mod store;

pub use budget::{BudgetError, BudgetStats, MemoryBudget, Reservation};
pub use column::{Column, Values, Window};
pub use error::CacheError;
pub use format::{ColumnKey, ValueType};
pub use source::SourceId;
pub use store::{Access, CacheConfig, CacheStats, EventCache, PackBuilder};

/// A fresh, empty folder for a unit test.
#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-cache-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create a test folder");
    dir
}
