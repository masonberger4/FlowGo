//! The harness end to end on small synthetic files: every pass must read the
//! same values, and a budget far smaller than the data must hold.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use flowgo_bench::memory;
use flowgo_bench::scan::{self, Params, ScanOptions};
use flowgo_bench::synth::{self, Storage};
use flowgo_cache::{Access, CacheConfig};
use flowgo_fcs::FcsFile;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("flowgo-bench-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const EVENTS: u64 = 100_000;
const PARAMS: usize = 12;

/// What the test process holds already, 4 MiB of slack, four workers of
/// 4 MiB, and 12 MiB for the cache: far less than the 43 MB of values the
/// scan test reads.
fn budget() -> u64 {
    memory::current().unwrap_or(16 << 20) + (32 << 20)
}

fn base(dir: &TempDir, files: Vec<PathBuf>) -> ScanOptions {
    let mut cache = CacheConfig::default();
    cache.window_events = 4096;
    cache.budget_wait = Duration::from_secs(60);
    ScanOptions {
        files,
        cache_dir: dir.0.join("cache"),
        budget_bytes: budget(),
        cache,
        params: Params::All,
        threads: 1,
        direct: true,
        keep: false,
        repeat: 1,
    }
}

#[test]
fn synthetic_files_read_back_as_written() {
    let dir = TempDir::new("synth");
    for (storage, name) in [(Storage::Float32, "f.fcs"), (Storage::UInt32, "i.fcs")] {
        let path = dir.0.join(name);
        synth::write_fcs(&path, 1000, 3, storage, 7).unwrap();
        let file = FcsFile::open(&path).unwrap();
        assert!(file.warnings().is_empty(), "{:?}", file.warnings());
        assert_eq!((file.event_count(), file.parameters().len()), (1000, 3));
        let mut rng = synth::Rng::new(7);
        let columns = file.read_columns::<f64>(&[0, 1, 2]).unwrap();
        for event in 0..1000 {
            for (param, column) in columns.iter().enumerate() {
                let random = rng.next_u64();
                let expected = match storage {
                    Storage::Float32 => f64::from((random >> (40 + param)) as f32),
                    Storage::UInt32 => f64::from((random >> 32) as u32),
                };
                assert_eq!(column[event], expected);
            }
        }
    }
    // A file without events is still a valid file.
    let empty = dir.0.join("empty.fcs");
    synth::write_fcs(&empty, 0, 2, Storage::Float32, 1).unwrap();
    assert_eq!(FcsFile::open(&empty).unwrap().event_count(), 0);
}

#[test]
fn every_pass_reads_the_same_values_inside_a_small_budget() {
    let dir = TempDir::new("scan");
    let mut files = Vec::new();
    // Half the files hold 32-bit integers, which the cache stores as f64.
    for n in 0..6u64 {
        let path = dir.0.join(format!("{n}.fcs"));
        let storage = if n % 2 == 0 {
            Storage::Float32
        } else {
            Storage::UInt32
        };
        synth::write_fcs(&path, EVENTS, PARAMS, storage, n + 1).unwrap();
        files.push(path);
    }
    let values = 6 * EVENTS * PARAMS as u64;
    for (threads, access) in [(1, Access::Mmap), (4, Access::Mmap), (2, Access::Read)] {
        let mut options = base(&dir, files.clone());
        options.threads = threads;
        options.cache.access = access;
        // Windows here are 16 or 32 KB. Map them anyway in the mapped runs.
        options.cache.map_min_bytes = 0;
        let report = scan::scan(&options).unwrap();
        assert_eq!(report.phases.len(), 3);
        assert!(report.checksums_match(), "{report}");
        for phase in &report.phases {
            assert_eq!((phase.events, phase.values), (6 * EVENTS, values));
            assert!(phase.budget_peak <= options.budget_bytes, "{report}");
        }
        assert_eq!(report.cache.columns_built, 6 * PARAMS as u64);
        assert_eq!(report.cache.packs, 6);
        assert_eq!(report.budget.refusals, 0, "{report}");
        assert!(report.budget.evictions > 0, "{report}");
        assert!(report.to_json().contains("\"checksums_match\": true"));
        assert!(
            report
                .to_string()
                .contains("every pass read the same values: yes")
        );
    }

    // A second run that keeps the cache builds nothing, and a subset of
    // parameters reads the same columns.
    let mut options = base(&dir, files.clone());
    options.keep = true;
    options.direct = false;
    options.params = Params::Named(vec!["P2".into(), "P11".into()]);
    let report = scan::scan(&options).unwrap();
    assert_eq!(report.cache.columns_built, 0);
    assert_eq!(report.phases[0].values, 6 * EVENTS * 2);
    assert!(report.checksums_match());

    // A disk cap smaller than the data still gives the right values: packs
    // are deleted and built again as the scan moves on.
    let mut options = base(&dir, files.clone());
    options.cache.max_disk_bytes = 10 << 20;
    options.params = Params::First(5);
    let report = scan::scan(&options).unwrap();
    assert!(report.checksums_match(), "{report}");
    assert!(report.cache.packs_evicted > 0, "{report}");
    assert!(report.cache.disk_bytes <= 10 << 20);

    // A parameter no file has is an error that names the file.
    let mut options = base(&dir, files);
    options.params = Params::Named(vec!["FSC-A".into()]);
    let error = scan::scan(&options).unwrap_err().to_string();
    assert!(error.contains("FSC-A") && error.contains(".fcs"), "{error}");
}
