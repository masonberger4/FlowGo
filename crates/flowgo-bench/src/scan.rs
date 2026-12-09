//! Scanning a set of FCS files directly and through the event cache.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use flowgo_cache::{BudgetStats, CacheConfig, CacheStats, EventCache, MemoryBudget, SourceId, Values};
use flowgo_fcs::FcsFile;

use crate::memory;

/// Any error of a benchmark run, with the file it happened on.
pub type Error = Box<dyn std::error::Error + Send + Sync>;

/// Which parameters of each file are read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Params {
    /// Every parameter.
    All,
    /// The first `n` parameters, or all when a file has fewer.
    First(usize),
    /// The parameters with these `$PnN` names. A file without one of them is
    /// an error.
    Named(Vec<String>),
}

/// What to scan and how.
#[derive(Clone, Debug)]
pub struct ScanOptions {
    /// The FCS files.
    pub files: Vec<PathBuf>,
    /// The cache folder. It must be empty or a FlowGo cache.
    pub cache_dir: PathBuf,
    /// The memory budget in bytes.
    pub budget_bytes: u64,
    /// The cache's settings, including its size cap.
    pub cache: CacheConfig,
    /// Which parameters are read.
    pub params: Params,
    /// Worker threads. Each works on one file at a time.
    pub threads: usize,
    /// Also scan straight from the FCS files, for comparison.
    pub direct: bool,
    /// Keep what the cache already holds. Otherwise it is emptied first, so
    /// the first cached pass measures building.
    pub keep: bool,
    /// Passes through the cache after the first one.
    pub repeat: usize,
}

/// One timed pass over all files.
#[derive(Clone, Debug)]
pub struct Phase {
    /// What the pass did.
    pub name: String,
    /// Wall-clock time.
    pub seconds: f64,
    /// Time inside `EventCache::columns`, summed over threads. This is where
    /// columns are built.
    pub column_seconds: f64,
    /// Events read, counted once per file.
    pub events: u64,
    /// Values read: events times parameters.
    pub values: u64,
    /// A checksum over every value and its position.
    pub checksum: u64,
    /// The most memory the budget had granted at one time, in bytes.
    pub budget_peak: u64,
    /// The most memory the system saw the process hold, in bytes. On Linux
    /// this is for the pass alone; on Windows, since the process started.
    pub process_peak: Option<u64>,
}

/// The result of [`scan`].
#[derive(Clone, Debug)]
pub struct Report {
    /// Number of files.
    pub files: usize,
    /// Their total size in bytes.
    pub fcs_bytes: u64,
    /// The passes, in the order they ran.
    pub phases: Vec<Phase>,
    /// The memory budget's counters at the end.
    pub budget: BudgetStats,
    /// The cache's counters at the end.
    pub cache: CacheStats,
    /// Worker threads used.
    pub threads: usize,
}

impl Report {
    /// True when every pass read exactly the same values.
    pub fn checksums_match(&self) -> bool {
        self.phases
            .windows(2)
            .all(|pair| pair[0].checksum == pair[1].checksum)
    }

    /// True when the process never held more memory than the budget allows.
    /// `None` where the system does not report it.
    pub fn inside_budget(&self) -> Option<bool> {
        let peaks: Option<Vec<u64>> = self.phases.iter().map(|p| p.process_peak).collect();
        Some(peaks?.into_iter().all(|peak| peak <= self.budget.limit))
    }

    /// The report as JSON, for keeping results over time.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\n");
        out += &format!(
            "  \"files\": {},\n  \"fcs_bytes\": {},\n",
            self.files, self.fcs_bytes
        );
        out += &format!("  \"threads\": {},\n", self.threads);
        out += &format!("  \"budget_limit\": {},\n", self.budget.limit);
        out += &format!("  \"budget_evictions\": {},\n", self.budget.evictions);
        out += &format!("  \"budget_refusals\": {},\n", self.budget.refusals);
        out += &format!("  \"cache_disk_bytes\": {},\n", self.cache.disk_bytes);
        out += &format!("  \"cache_packs\": {},\n", self.cache.packs);
        out += &format!("  \"cache_columns_built\": {},\n", self.cache.columns_built);
        out += &format!("  \"cache_packs_evicted\": {},\n", self.cache.packs_evicted);
        out += &format!("  \"checksums_match\": {},\n", self.checksums_match());
        let inside = self.inside_budget().map_or("null".to_string(), |b| b.to_string());
        out += &format!("  \"inside_budget\": {inside},\n  \"phases\": [\n");
        for (i, p) in self.phases.iter().enumerate() {
            let peak = p.process_peak.map_or("null".to_string(), |b| b.to_string());
            out += &format!(
                "    {{\"name\": \"{}\", \"seconds\": {:.4}, \"column_seconds\": {:.4}, \"events\": {}, \
                 \"values\": {}, \"checksum\": \"{:016x}\", \"budget_peak\": {}, \"process_peak\": {peak}}}{}\n",
                p.name,
                p.seconds,
                p.column_seconds,
                p.events,
                p.values,
                p.checksum,
                p.budget_peak,
                if i + 1 < self.phases.len() { "," } else { "" }
            );
        }
        out += "  ]\n}\n";
        out
    }
}

/// A byte count in the largest unit that keeps it readable.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

/// A count with thousands separators.
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let events = self.phases.first().map_or(0, |p| p.events);
        let values = self.phases.first().map_or(0, |p| p.values);
        writeln!(
            f,
            "{} files, {} of FCS, {} events, {} values per pass, {} thread{}",
            count(self.files as u64),
            bytes(self.fcs_bytes),
            count(events),
            count(values),
            self.threads,
            if self.threads == 1 { "" } else { "s" }
        )?;
        writeln!(f, "memory budget {}", bytes(self.budget.limit))?;
        writeln!(f)?;
        writeln!(
            f,
            "{:<28} {:>9} {:>14} {:>13} {:>13}",
            "pass", "seconds", "values/second", "budget peak", "process peak"
        )?;
        for p in &self.phases {
            writeln!(
                f,
                "{:<28} {:>9.2} {:>14} {:>13} {:>13}",
                p.name,
                p.seconds,
                count((p.values as f64 / p.seconds.max(1e-9)) as u64),
                bytes(p.budget_peak),
                p.process_peak.map_or("unknown".to_string(), bytes)
            )?;
        }
        writeln!(f)?;
        writeln!(
            f,
            "cache: {} in {} packs, {} columns built, {} packs deleted for the size cap",
            bytes(self.cache.disk_bytes),
            count(self.cache.packs as u64),
            count(self.cache.columns_built),
            count(self.cache.packs_evicted)
        )?;
        writeln!(
            f,
            "budget: {} windows dropped to make room, {} requests refused",
            count(self.budget.evictions),
            count(self.budget.refusals)
        )?;
        writeln!(
            f,
            "every pass read the same values: {}",
            if self.checksums_match() { "yes" } else { "NO" }
        )?;
        match self.inside_budget() {
            Some(true) => writeln!(f, "process memory stayed inside the budget: yes"),
            Some(false) => writeln!(f, "process memory stayed inside the budget: NO"),
            None => writeln!(f, "process memory: not reported by this system"),
        }
    }
}

/// Folds one value into a column's checksum. The position is part of it, so
/// values in the wrong order do not cancel out, and the sum does not depend
/// on the order the values are visited in.
#[inline]
fn fold(sum: u64, position: u64, value: f64) -> u64 {
    sum.wrapping_add(value.to_bits().wrapping_mul(2 * position + 1))
}

/// Folds a run of consecutive values, the first of which is at `first`.
#[inline]
fn fold_run(sum: u64, first: u64, values: impl Iterator<Item = f64>) -> u64 {
    (first..)
        .zip(values)
        .fold(sum, |sum, (position, value)| fold(sum, position, value))
}

/// An odd multiplier that differs per index, to combine checksums of
/// columns and of files without letting them cancel.
fn weight(index: u64) -> u64 {
    index.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1
}

#[derive(Clone, Copy, Default)]
struct Tally {
    events: u64,
    values: u64,
    checksum: u64,
    column_time: Duration,
}

fn choose<S>(file: &FcsFile<S>, params: &Params) -> Result<Vec<usize>, Error>
where
    S: flowgo_fcs::ReadAt,
{
    let count = file.parameters().len();
    match params {
        Params::All => Ok((0..count).collect()),
        Params::First(n) => Ok((0..count.min(*n)).collect()),
        Params::Named(names) => names
            .iter()
            .map(|name| {
                file.parameter_index(name)
                    .ok_or_else(|| format!("no parameter named {name}").into())
            })
            .collect(),
    }
}

/// Reads the chosen parameters straight from the FCS file, a block of about
/// 1 MiB at a time. The block and one decoded column of it come out of the
/// worker's [`WORKER_BYTES`].
fn scan_direct(path: &Path, params: &Params) -> Result<Tally, Error> {
    let file = FcsFile::open(path)?;
    let chosen = choose(&file, params)?;
    let mut sums = vec![0u64; chosen.len()];
    let mut values = Vec::<f64>::new();
    let mut reader = file.events();
    while let Some(block) = reader.next_block()? {
        for (sum, &param) in sums.iter_mut().zip(&chosen) {
            values.clear();
            block.column(param, &mut values)?;
            *sum = fold_run(*sum, block.first_event(), values.iter().copied());
        }
    }
    Ok(tally(&file, &chosen, &sums, Duration::ZERO))
}

/// Reads the chosen parameters through the cache.
fn scan_cached(path: &Path, params: &Params, cache: &EventCache) -> Result<Tally, Error> {
    let file = FcsFile::open(path)?;
    let chosen = choose(&file, params)?;
    let source = SourceId::of(&file)?;
    let started = Instant::now();
    let columns = cache.columns(&file, source, &chosen)?;
    let column_time = started.elapsed();
    let mut sums = vec![0u64; chosen.len()];
    for (sum, column) in sums.iter_mut().zip(&columns) {
        for window in column.windows() {
            let window = window?;
            let first = window.first_event();
            *sum = match window.values() {
                Values::F32(values) => fold_run(*sum, first, values.iter().map(|v| f64::from(*v))),
                Values::F64(values) => fold_run(*sum, first, values.iter().copied()),
            };
        }
    }
    Ok(tally(&file, &chosen, &sums, column_time))
}

fn tally<S: flowgo_fcs::ReadAt>(
    file: &FcsFile<S>,
    chosen: &[usize],
    sums: &[u64],
    column_time: Duration,
) -> Tally {
    let checksum = chosen.iter().zip(sums).fold(0u64, |total, (param, sum)| {
        total.wrapping_add(sum.wrapping_mul(weight(*param as u64)))
    });
    Tally {
        events: file.event_count(),
        values: file.event_count() * chosen.len() as u64,
        checksum,
        column_time,
    }
}

/// Allowance for what the process will come to hold that nothing measures
/// in advance: program code that is not loaded yet, and freed memory the
/// allocator keeps for reuse.
const PROCESS_SLACK: u64 = 4 << 20;

/// Memory each worker thread may use outside the cache: the open file's
/// keyword index, one block of events and one decoded column when reading
/// without the cache, and its stack.
const WORKER_BYTES: u64 = 4 << 20;

/// Runs `work` on every file with `threads` workers and times the pass.
fn pass(
    name: &str,
    files: &[PathBuf],
    threads: usize,
    budget: &MemoryBudget,
    wait: Duration,
    work: impl Fn(&Path) -> Result<Tally, Error> + Sync,
) -> Result<Phase, Error> {
    budget.reset_peak();
    memory::reset_peak();
    let next = AtomicUsize::new(0);
    let total = Mutex::new(Tally::default());
    let failure: Mutex<Option<Error>> = Mutex::new(None);
    let started = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                let mut mine = Tally::default();
                let _memory = match budget.reserve_within(WORKER_BYTES, wait) {
                    Ok(memory) => memory,
                    Err(error) => {
                        let mut failure = failure.lock().unwrap_or_else(|e| e.into_inner());
                        failure.get_or_insert_with(|| format!("a worker thread: {error}").into());
                        return;
                    }
                };
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(index) else {
                        break;
                    };
                    match work(path) {
                        Ok(tally) => {
                            mine.events += tally.events;
                            mine.values += tally.values;
                            mine.column_time += tally.column_time;
                            mine.checksum = mine
                                .checksum
                                .wrapping_add(tally.checksum.wrapping_mul(weight(index as u64)));
                        }
                        Err(error) => {
                            let mut failure = failure.lock().unwrap_or_else(|e| e.into_inner());
                            failure.get_or_insert_with(|| format!("{}: {error}", path.display()).into());
                            // Send the other workers home.
                            next.store(files.len(), Ordering::Relaxed);
                            break;
                        }
                    }
                }
                let mut total = total.lock().unwrap_or_else(|e| e.into_inner());
                total.events += mine.events;
                total.values += mine.values;
                total.column_time += mine.column_time;
                total.checksum = total.checksum.wrapping_add(mine.checksum);
            });
        }
    });
    let seconds = started.elapsed().as_secs_f64();
    if let Some(error) = failure.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(error);
    }
    let total = total.into_inner().unwrap_or_else(|e| e.into_inner());
    Ok(Phase {
        name: name.to_string(),
        seconds,
        column_seconds: total.column_time.as_secs_f64(),
        events: total.events,
        values: total.values,
        checksum: total.checksum,
        budget_peak: budget.stats().peak,
        process_peak: memory::peak(),
    })
}

/// Scans the files as [`ScanOptions`] says and reports what it measured.
pub fn scan(options: &ScanOptions) -> Result<Report, Error> {
    let files = &options.files;
    let threads = options.threads.max(1);
    let mut fcs_bytes = 0;
    for path in files {
        fcs_bytes += std::fs::metadata(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
    }
    // The budget is the allowance of the whole process, so what the process
    // holds before it reads a single event is charged first.
    let budget = MemoryBudget::new(options.budget_bytes);
    let _process = budget.try_reserve(memory::current().unwrap_or(16 << 20) + PROCESS_SLACK)?;
    let cache = EventCache::open(&options.cache_dir, options.cache.clone(), &budget)?;
    if !options.keep {
        cache.clear();
    }
    let wait = options.cache.budget_wait;

    let mut phases = Vec::new();
    if options.direct {
        phases.push(pass(
            "FCS files, no cache",
            files,
            threads,
            &budget,
            wait,
            |path| scan_direct(path, &options.params),
        )?);
    }
    let first = if options.keep {
        "cache, as found"
    } else {
        "cache, first use (builds)"
    };
    phases.push(pass(first, files, threads, &budget, wait, |path| {
        scan_cached(path, &options.params, &cache)
    })?);
    for _ in 0..options.repeat {
        phases.push(pass(
            "cache, columns on disk",
            files,
            threads,
            &budget,
            wait,
            |path| scan_cached(path, &options.params, &cache),
        )?);
    }
    Ok(Report {
        files: files.len(),
        fcs_bytes,
        phases,
        budget: budget.stats(),
        cache: cache.stats(),
        threads,
    })
}
