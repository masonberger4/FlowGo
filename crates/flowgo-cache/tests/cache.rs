//! The event cache against the FCS reader: exact values, reuse, the memory
//! budget, the size cap and recovery from damaged files.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use flowgo_cache::{
    Access, BudgetError, CacheConfig, CacheError, Column, ColumnKey, EventCache, MemoryBudget, SourceId,
    ValueType, Values,
};
use flowgo_fcs::{FcsFile, ReadOptions};

/// A folder that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flowgo-cache-test-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Small windows, all of them mapped, so the tests exercise the mapping.
fn config(window_events: u64) -> CacheConfig {
    let mut config = CacheConfig::default();
    config.window_events = window_events;
    config.map_min_bytes = 0;
    config.budget_wait = Duration::ZERO;
    config
}

fn open(dir: &TempDir, config: CacheConfig, budget: &MemoryBudget) -> EventCache {
    EventCache::open(dir.path(), config, budget).unwrap()
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(name)
}

const FIXTURES: [&str; 5] = [
    "cyflow_cube8_fcs3.0_int16.fcs",
    "cytek_xp5_fcs3.0_int24.fcs",
    "facscalibur_fcs2.0_int16.fcs",
    "fortessa_fcs3.0_float_be.fcs",
    "macsquant_fcs3.1_supplemental_text.fcs",
];

/// Every pack file under a cache folder.
fn packs(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "fgp") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// A column's values through its windows, as bit patterns of `f64`.
fn bits(column: &Column) -> Vec<u64> {
    let mut out = Vec::new();
    let mut next = 0;
    for window in column.windows() {
        let window = window.unwrap();
        assert_eq!(window.first_event(), next);
        assert!(!window.is_empty());
        assert_eq!(window.len(), window.values().len());
        next += window.len() as u64;
        out.extend(window.values().iter().map(f64::to_bits));
    }
    assert_eq!(next, column.len());
    out
}

fn reader_bits<S: flowgo_fcs::ReadAt>(file: &FcsFile<S>, param: usize) -> Vec<u64> {
    file.read_column::<f64>(param)
        .unwrap()
        .into_iter()
        .map(f64::to_bits)
        .collect()
}

/// A little-endian FCS 3.1 file of 32-bit integers: `(name, $PnR, values)`.
fn int_fcs(columns: &[(&str, u64, Vec<u32>)]) -> Vec<u8> {
    let events = columns[0].2.len();
    let mut text = String::from("/$BEGINANALYSIS/0/$ENDANALYSIS/0/$BEGINSTEXT/0/$ENDSTEXT/0");
    text += "/$BEGINDATA/@@@@BEGIN@/$ENDDATA/@@@@@@END@/$BYTEORD/1,2,3,4/$DATATYPE/I/$MODE/L/$NEXTDATA/0";
    text += &format!("/$PAR/{}/$TOT/{events}", columns.len());
    for (n, (name, range, values)) in columns.iter().enumerate() {
        assert_eq!(values.len(), events);
        let n = n + 1;
        text += &format!("/$P{n}B/32/$P{n}E/0,0/$P{n}N/{name}/$P{n}R/{range}");
    }
    text.push('/');
    let text_begin = 58;
    let data_begin = text_begin + text.len();
    let data_end = data_begin + events * 4 * columns.len() - 1;
    let text = text
        .replace("@@@@BEGIN@", &format!("{data_begin:010}"))
        .replace("@@@@@@END@", &format!("{data_end:010}"));
    let mut out = format!(
        "FCS3.1    {text_begin:>8}{:>8}{data_begin:>8}{data_end:>8}{:>8}{:>8}",
        data_begin - 1,
        0,
        0
    )
    .into_bytes();
    out.extend_from_slice(text.as_bytes());
    for event in 0..events {
        for (_, _, values) in columns {
            out.extend_from_slice(&values[event].to_le_bytes());
        }
    }
    out
}

fn open_bytes(bytes: Vec<u8>) -> FcsFile<Vec<u8>> {
    FcsFile::from_source(bytes, &ReadOptions::default()).unwrap()
}

#[test]
fn columns_hold_what_the_reader_decodes_bit_for_bit() {
    let dir = TempDir::new("exact");
    let budget = MemoryBudget::new(8 << 20);
    for access in [Access::Mmap, Access::Read] {
        let mut config = config(1000);
        config.access = access;
        let cache = open(&dir, config, &budget);
        cache.clear();
        for name in FIXTURES {
            let file = FcsFile::open(fixture(name)).unwrap();
            let source = SourceId::of(&file).unwrap();
            let params: Vec<usize> = (0..file.parameters().len()).collect();
            let columns = cache.columns(&file, source, &params).unwrap();
            assert_eq!(columns.len(), params.len());
            for (&param, column) in params.iter().zip(&columns) {
                assert_eq!(column.key(), ColumnKey::Parameter(param as u32));
                assert_eq!(column.len(), file.event_count());
                assert_eq!(column.is_empty(), file.event_count() == 0);
                assert_eq!(column.window_count(), file.event_count().div_ceil(1000));
                // Floats, and integers of 24 bits or fewer, are exact in f32.
                let parameter = &file.parameters()[param];
                let narrow = parameter.data_type == flowgo_fcs::DataType::Float
                    || file.layout().integer_max(param).is_some_and(|max| max <= 1 << 24);
                let expected = if narrow { ValueType::F32 } else { ValueType::F64 };
                assert_eq!(column.value_type(), expected, "{name} parameter {param}");
                assert_eq!(
                    bits(column),
                    reader_bits(&file, param),
                    "{name} parameter {param}"
                );
            }
        }
        let stats = cache.stats();
        assert_eq!(stats.packs, FIXTURES.len());
        assert_eq!(stats.sources, FIXTURES.len());
        assert_eq!(stats.map_fallbacks, 0);
        assert!(stats.windows_mapped + stats.windows_read > 100);
        match access {
            Access::Mmap => assert_eq!(stats.windows_read, 0),
            Access::Read => assert_eq!(stats.windows_mapped, 0),
        }
        assert!(budget.stats().peak <= 8 << 20);
    }
}

#[test]
fn small_windows_are_read_and_large_ones_mapped() {
    let dir = TempDir::new("hybrid");
    let mut config = CacheConfig::default();
    config.window_events = 1000;
    // A full window of 1000 f32 values is 4000 bytes.
    config.map_min_bytes = 4000;
    let cache = open(&dir, config, &MemoryBudget::default());
    let column = derived(&cache, 1, 1, 2500);
    assert_eq!(bits(&column).len(), 2500);
    let stats = cache.stats();
    // Two full windows are mapped. The last, of 500 values, is read.
    assert_eq!(
        (stats.windows_mapped, stats.windows_read, stats.map_fallbacks),
        (2, 1, 0)
    );
    let last = column.window(2).unwrap();
    assert_eq!(last.values().get(499), Some(2499.0 + 1.0));
    assert_eq!(CacheConfig::default().map_min_bytes, 1 << 20);
}

#[test]
fn integers_too_large_for_f32_are_stored_as_f64() {
    let dir = TempDir::new("wide");
    let cache = open(&dir, config(7), &MemoryBudget::default());
    // Like a Bio-Rad ZE5: 32-bit integers that use the whole width. The
    // values around 2^24 and at the top are the ones f32 cannot hold.
    let big: Vec<u32> = (0..40u32)
        .map(|i| match i % 4 {
            0 => (1 << 24) + i,
            1 => u32::MAX - i,
            2 => i,
            _ => 0x7fff_fff0 + i,
        })
        .collect();
    let small: Vec<u32> = (0..40u32).map(|i| i * 6553).collect();
    let file = open_bytes(int_fcs(&[
        ("Wide", 4_294_967_296, big.clone()),
        ("Narrow", 262_144, small.clone()),
        ("Odd", 2_147_483_647, big.clone()),
    ]));
    let source = SourceId::of(&file).unwrap();
    let columns = cache.columns(&file, source, &[0, 1, 2]).unwrap();
    assert_eq!(columns[0].value_type(), ValueType::F64);
    // 32 bits of storage, but $PnR says 18 bits are used.
    assert_eq!(columns[1].value_type(), ValueType::F32);
    assert_eq!(columns[2].value_type(), ValueType::F64);
    for (param, column) in columns.iter().enumerate() {
        assert_eq!(bits(column), reader_bits(&file, param));
    }
    let mut wide = Vec::new();
    columns[0].read_into(0..40, &mut wide).unwrap();
    assert_eq!(wide, big.iter().map(|v| f64::from(*v)).collect::<Vec<_>>());
}

#[test]
fn a_second_request_finds_the_columns_on_disk() {
    let dir = TempDir::new("reuse");
    let budget = MemoryBudget::default();
    let file = FcsFile::open(fixture(FIXTURES[0])).unwrap();
    let source = SourceId::of(&file).unwrap();
    let first = {
        let cache = open(&dir, config(4096), &budget);
        let columns = cache.columns(&file, source, &[0, 2]).unwrap();
        let again = cache.columns(&file, source, &[2, 0, 2]).unwrap();
        let stats = cache.stats();
        assert_eq!(
            (stats.columns_built, stats.columns_reused, stats.packs),
            (2, 3, 1)
        );
        assert_eq!(bits(&again[0]), bits(&columns[1]));
        assert_eq!(bits(&again[2]), bits(&columns[1]));
        bits(&columns[0])
    };
    // A new session finds the same pack.
    let cache = open(&dir, config(4096), &budget);
    assert_eq!(cache.stats().packs, 1);
    let column = cache.column(&file, source, 0).unwrap();
    assert_eq!(bits(&column), first);
    // A parameter that was not asked for before goes into a second pack.
    let more = cache.columns(&file, source, &[0, 1, 2]).unwrap();
    assert_eq!(bits(&more[1]), reader_bits(&file, 1));
    let stats = cache.stats();
    assert_eq!(
        (
            stats.columns_built,
            stats.columns_reused,
            stats.packs,
            stats.sources
        ),
        (1, 3, 2, 1)
    );
    assert_eq!(
        stats.disk_bytes,
        packs(dir.path())
            .iter()
            .map(|p| p.metadata().unwrap().len())
            .sum::<u64>()
    );
}

#[test]
fn the_id_follows_the_content_not_the_path() {
    let bytes = fs::read(fixture(FIXTURES[3])).unwrap();
    let on_disk = SourceId::of(&FcsFile::open(fixture(FIXTURES[3])).unwrap()).unwrap();
    let file = open_bytes(bytes.clone());
    assert_eq!(SourceId::of(&file).unwrap(), on_disk);

    // One changed event value, or one changed keyword, is a different data set.
    let ints = int_fcs(&[("A", 1000, vec![5, 70_000, 1023])]);
    let original = SourceId::of(&open_bytes(ints.clone())).unwrap();
    let mut changed = ints.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert_ne!(SourceId::of(&open_bytes(changed)).unwrap(), original);
    let renamed = int_fcs(&[("B", 1000, vec![5, 70_000, 1023])]);
    assert_ne!(SourceId::of(&open_bytes(renamed)).unwrap(), original);

    // So is the same file read with another integer mask.
    let mut standard = ReadOptions::default();
    standard.integer_mask = flowgo_fcs::IntegerMask::Standard;
    let masked = FcsFile::from_source(ints.clone(), &standard).unwrap();
    assert_ne!(
        SourceId::of(&open_bytes(ints)).unwrap(),
        SourceId::of(&masked).unwrap()
    );
    assert_ne!(SourceId::of(&masked).unwrap(), on_disk);
}

#[test]
fn windows_stay_inside_a_small_budget() {
    let dir = TempDir::new("budget");
    let file = FcsFile::open(fixture("cytek_xp5_fcs3.0_int24.fcs")).unwrap();
    let source = SourceId::of(&file).unwrap();
    let params: Vec<usize> = (0..file.parameters().len()).collect();
    let expected: Vec<Vec<u64>> = params.iter().map(|p| reader_bits(&file, *p)).collect();

    let build_budget = MemoryBudget::default();
    drop(
        open(&dir, config(1000), &build_budget)
            .columns(&file, source, &params)
            .unwrap(),
    );

    // Eight pages. A window of 1000 f32 values is 4000 bytes, which is one
    // page or two depending on where it starts in the file.
    let limit = 8 * 4096;
    let budget = MemoryBudget::new(limit);
    let cache = open(&dir, config(1000), &budget);
    let columns = cache.columns(&file, source, &params).unwrap();
    assert!(
        columns[0].window_count() > 8,
        "the test needs more windows than fit"
    );
    for _ in 0..2 {
        for (column, expected) in columns.iter().zip(&expected) {
            assert_eq!(&bits(column), expected);
        }
    }
    let stats = budget.stats();
    assert!(
        stats.peak <= limit && stats.peak > limit - 2 * 4096,
        "peak {}",
        stats.peak
    );
    assert!(stats.evictions > 0);
    assert_eq!(stats.refusals, 0);
    assert!((4..=8).contains(&cache.stats().windows.entries));
    // Beside the windows, the budget holds the pack's directory.
    let directory = stats.used - cache.stats().windows.bytes;
    assert!((512..2048).contains(&directory), "directory {directory}");

    // Windows that are held cannot be dropped, so only so many fit.
    let mut held = Vec::new();
    let refusal = loop {
        match columns[0].window(held.len() as u64) {
            Ok(window) => held.push(window),
            Err(error) => break error,
        }
    };
    assert!((4..=8).contains(&held.len()), "{} windows fit", held.len());
    assert!(
        matches!(refusal, CacheError::Budget(BudgetError::InUse { .. })),
        "{refusal:?}"
    );
    assert!(budget.stats().peak <= limit);
    drop(held);
    columns[1].window(0).unwrap();

    // A window that is still in memory is handed out again without loading.
    let hits = cache.stats().windows.hits;
    columns[1].window(0).unwrap();
    assert_eq!(cache.stats().windows.hits, hits + 1);
    match columns[1].window(columns[1].window_count()) {
        Err(CacheError::Invalid(_)) => {}
        other => panic!("expected an invalid request, got {other:?}"),
    }
}

#[test]
fn a_build_that_does_not_fit_in_memory_fails_cleanly() {
    let dir = TempDir::new("nomem");
    let budget = MemoryBudget::new(64 << 10);
    let cache = open(&dir, config(1000), &budget);
    let file = FcsFile::open(fixture(FIXTURES[1])).unwrap();
    let source = SourceId::of(&file).unwrap();
    match cache.column(&file, source, 0) {
        Err(CacheError::Budget(_)) => {}
        other => panic!("expected a budget refusal, got {other:?}"),
    }
    assert_eq!(budget.used(), 0);
    assert!(packs(dir.path()).is_empty());
    assert_eq!(cache.stats().disk_bytes, 0);
    // With enough memory the same request works.
    budget.set_limit(16 << 20);
    assert_eq!(
        bits(&cache.column(&file, source, 0).unwrap()),
        reader_bits(&file, 0)
    );
}

/// Adds a pack with one f32 column of `events` values to the cache.
fn derived(cache: &EventCache, source: u8, id: u128, events: usize) -> Column {
    let values: Vec<f32> = (0..events).map(|i| i as f32 + f32::from(source)).collect();
    let mut builder = cache
        .builder(
            SourceId::from_bytes([source; 16]),
            events as u64,
            &[(ColumnKey::Derived(id), ValueType::F32)],
        )
        .unwrap();
    builder.push_f32(0, &values).unwrap();
    builder.finish().unwrap().pop().unwrap()
}

#[test]
fn scratch_memory_is_charged_while_a_pack_is_built() {
    let dir = TempDir::new("scratch");
    let budget = MemoryBudget::new(64 << 20);
    let cache = open(&dir, config(1000), &budget);
    let source = SourceId::from_bytes([7; 16]);
    let columns = [(ColumnKey::Derived(1), ValueType::F32)];
    let scratch = 3 << 20;

    let plain = cache.builder(source, 1000, &columns).unwrap();
    let without = budget.used();
    drop(plain);
    assert_eq!(budget.used(), 0);

    let mut builder = cache
        .builder_with_scratch(source, 1000, &columns, scratch)
        .unwrap();
    assert_eq!(budget.used(), without + scratch);
    builder.push_f32(0, &vec![1.5; 1000]).unwrap();
    let column = builder.finish().unwrap().pop().unwrap();
    // The scratch memory and the build buffers went back.
    assert!(budget.used() < 1 << 20);
    assert_eq!(bits(&column)[999], 1.5f64.to_bits());

    // Scratch memory that does not fit the budget is refused, and nothing
    // is left behind.
    drop(column);
    let before = packs(dir.path()).len();
    match cache.builder_with_scratch(source, 1000, &[(ColumnKey::Derived(2), ValueType::F32)], 1 << 30) {
        Err(CacheError::Budget(_)) => {}
        other => panic!("expected the budget to refuse, got {:?}", other.map(|_| ())),
    }
    assert_eq!(packs(dir.path()).len(), before);
}

#[test]
fn the_size_cap_deletes_the_packs_used_longest_ago() {
    let dir = TempDir::new("cap");
    let pack_bytes = 64 + 40 + 4000;
    let mut config = config(1000);
    config.max_disk_bytes = 3 * pack_bytes;
    let cache = open(&dir, config.clone(), &MemoryBudget::default());
    let source = |n: u8| SourceId::from_bytes([n; 16]);
    let key = ColumnKey::Derived(9);

    for n in 1..=3 {
        drop(derived(&cache, n, 9, 1000));
    }
    assert_eq!(cache.stats().disk_bytes, 3 * pack_bytes);
    // Use 1 again, and hold 2. The oldest pack that can go is then 3.
    drop(cache.lookup(source(1), key).unwrap().unwrap());
    let held = cache.lookup(source(2), key).unwrap().unwrap();
    drop(derived(&cache, 4, 9, 1000));
    assert!(cache.lookup(source(3), key).unwrap().is_none());
    assert!(cache.lookup(source(1), key).unwrap().is_some());
    assert!(cache.lookup(source(4), key).unwrap().is_some());
    let stats = cache.stats();
    assert_eq!(
        (stats.packs, stats.packs_evicted, stats.bytes_evicted),
        (3, 1, pack_bytes)
    );
    assert_eq!(stats.disk_bytes, 3 * pack_bytes);
    assert_eq!(packs(dir.path()).len(), 3);

    // The held pack survives any number of builds, and still reads.
    for n in 5..=9 {
        drop(derived(&cache, n, 9, 1000));
    }
    assert_eq!(bits(&held)[999], (999.0f64 + 2.0).to_bits());
    assert!(cache.stats().disk_bytes <= 3 * pack_bytes);

    // A pack larger than the cap is refused and leaves nothing behind.
    match cache.builder(source(10), 4000, &[(key, ValueType::F32)]) {
        Err(CacheError::CapTooSmall { needed, cap }) => {
            assert_eq!((needed, cap), (64 + 40 + 16_000, 3 * pack_bytes));
        }
        other => panic!("expected the cap to refuse, got {:?}", other.map(|_| ())),
    }
    assert_eq!(packs(dir.path()).len(), 3);
    drop(held);
    drop(cache);

    // A lower cap takes effect when the cache is opened.
    config.max_disk_bytes = pack_bytes;
    let cache = open(&dir, config, &MemoryBudget::default());
    assert_eq!(cache.stats().packs, 1);
    assert_eq!(packs(dir.path()).len(), 1);
}

#[test]
fn a_damaged_pack_is_deleted_and_built_again() {
    let file = FcsFile::open(fixture(FIXTURES[2])).unwrap();
    let source = SourceId::of(&file).unwrap();
    let expected = reader_bits(&file, 1);
    type Damage = fn(&Path);
    let damage: [(&str, Damage); 4] = [
        ("header", |path| {
            let mut bytes = fs::read(path).unwrap();
            bytes[20] ^= 0xff;
            fs::write(path, bytes).unwrap();
        }),
        ("cut short", |path| {
            let len = path.metadata().unwrap().len();
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_len(len - 100)
                .unwrap();
        }),
        ("empty", |path| fs::write(path, b"").unwrap()),
        ("another file", |path| fs::write(path, vec![7u8; 5000]).unwrap()),
    ];
    for (what, break_it) in damage {
        let dir = TempDir::new("damage");
        let budget = MemoryBudget::default();
        drop(open(&dir, config(500), &budget).column(&file, source, 1).unwrap());
        let before = packs(dir.path());
        assert_eq!(before.len(), 1);
        break_it(&before[0]);

        let cache = open(&dir, config(500), &budget);
        let column = cache.column(&file, source, 1).unwrap();
        assert_eq!(bits(&column), expected, "{what}");
        let stats = cache.stats();
        assert_eq!(
            (stats.packs_damaged, stats.columns_built, stats.packs),
            (1, 1, 1),
            "{what}"
        );
        let after = packs(dir.path());
        assert_eq!(after.len(), 1, "{what}");
        assert_ne!(after, before, "{what}");
    }
}

#[test]
fn only_an_empty_folder_or_a_cache_is_accepted() {
    let dir = TempDir::new("marker");
    let budget = MemoryBudget::default();
    fs::create_dir_all(dir.path()).unwrap();
    fs::write(dir.path().join("thesis.docx"), b"important").unwrap();
    match EventCache::open(dir.path(), CacheConfig::default(), &budget) {
        Err(CacheError::NotACache(path)) => assert_eq!(path, dir.path()),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

    // A folder that does not exist yet is created, and opens again later.
    let fresh = dir.path().join("a").join("b");
    let cache = EventCache::open(&fresh, CacheConfig::default(), &budget).unwrap();
    assert_eq!(cache.root(), fresh);
    drop(derived(&cache, 1, 1, 10));
    drop(cache);
    let cache = EventCache::open(&fresh, CacheConfig::default(), &budget).unwrap();
    assert_eq!(cache.stats().packs, 1);

    let mut zero = CacheConfig::default();
    zero.window_events = 0;
    assert!(matches!(
        EventCache::open(&fresh, zero, &budget),
        Err(CacheError::Invalid(_))
    ));
}

#[test]
fn a_build_that_is_abandoned_leaves_nothing_behind() {
    let dir = TempDir::new("abandon");
    let budget = MemoryBudget::default();
    let cache = open(&dir, config(100), &budget);
    let source = SourceId::from_bytes([3; 16]);
    let columns = [
        (ColumnKey::Derived(1), ValueType::F32),
        (ColumnKey::Derived(2), ValueType::F64),
    ];
    let files = |dir: &TempDir| {
        let mut all = Vec::new();
        let mut stack = vec![dir.path().to_path_buf()];
        while let Some(d) = stack.pop() {
            for entry in fs::read_dir(d).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path)
                } else {
                    all.push(path)
                }
            }
        }
        all.len()
    };

    let mut builder = cache.builder(source, 10, &columns).unwrap();
    assert_eq!(files(&dir), 2, "the marker and one temporary file");
    builder.push_f32(0, &[1.0; 10]).unwrap();
    // The wrong type, too many values and an unknown column are refused.
    assert!(matches!(builder.push_f32(1, &[1.0]), Err(CacheError::Invalid(_))));
    assert!(matches!(builder.push_f64(0, &[1.0]), Err(CacheError::Invalid(_))));
    assert!(matches!(builder.push_f32(0, &[1.0]), Err(CacheError::Invalid(_))));
    assert!(matches!(builder.push_f64(2, &[1.0]), Err(CacheError::Invalid(_))));
    builder.push_f64(1, &[2.0; 9]).unwrap();
    // One value short.
    assert!(matches!(builder.finish(), Err(CacheError::Invalid(_))));
    assert_eq!(files(&dir), 1);
    assert_eq!(budget.used(), 0);
    assert!(cache.lookup(source, ColumnKey::Derived(1)).unwrap().is_none());
    assert_eq!(cache.stats().disk_bytes, 0);

    drop(cache.builder(source, 10, &columns).unwrap());
    assert_eq!(files(&dir), 1);
    assert!(matches!(
        cache.builder(source, 10, &[]),
        Err(CacheError::Invalid(_))
    ));
    assert!(matches!(
        cache.builder(source, 10, &[columns[0], columns[0]]),
        Err(CacheError::Invalid(_))
    ));
    // The space promised to abandoned builds was given back: the cap still
    // has room for a pack.
    let mut builder = cache.builder(source, 10, &columns).unwrap();
    builder.push_f32(0, &[1.5; 10]).unwrap();
    builder.push_f64(1, &[2.5; 4]).unwrap();
    builder.push_f64(1, &[3.5; 6]).unwrap();
    let built = builder.finish().unwrap();
    assert_eq!(built[0].value_type(), ValueType::F32);
    let mut values = Vec::new();
    built[1].read_into(2..7, &mut values).unwrap();
    assert_eq!(values, [2.5, 2.5, 3.5, 3.5, 3.5]);
    assert!(matches!(
        built[1].read_into(5..11, &mut values),
        Err(CacheError::Invalid(_))
    ));
    assert_eq!(built[0].window(0).unwrap().values(), Values::F32(&[1.5; 10]));
    assert_eq!(built[0].window(0).unwrap().values().get(9), Some(1.5));
    assert_eq!(built[0].window(0).unwrap().values().get(10), None);
}

#[test]
fn files_left_by_a_build_that_died_are_cleaned_up() {
    let dir = TempDir::new("stale");
    let budget = MemoryBudget::default();
    let cache = open(&dir, config(100), &budget);
    let column = derived(&cache, 1, 1, 10);
    drop(column);
    drop(cache);
    let folder = packs(dir.path())[0].parent().unwrap().to_path_buf();
    let old = folder.join("00000000000000aa.tmp");
    let new = folder.join("00000000000000bb.tmp");
    fs::write(&old, b"half a pack").unwrap();
    fs::write(&new, b"half a pack").unwrap();
    let yesterday = SystemTime::now() - Duration::from_secs(24 * 3600);
    File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(yesterday)
        .unwrap();

    let cache = open(&dir, config(100), &budget);
    assert!(!old.exists(), "a day-old temporary file is removed");
    assert!(
        new.exists(),
        "a fresh one may belong to a build in another process"
    );
    assert_eq!(cache.stats().packs, 1);
}

#[test]
fn packs_can_be_removed_and_rebuilt() {
    let dir = TempDir::new("remove");
    let cache = open(&dir, config(100), &MemoryBudget::default());
    let source = |n: u8| SourceId::from_bytes([n; 16]);
    drop(derived(&cache, 1, 1, 50));
    drop(derived(&cache, 1, 2, 50));
    let held = derived(&cache, 2, 1, 50);
    held.window(0).unwrap();

    let one_pack = 64 + 40 + 200;
    assert_eq!(cache.remove_source(source(1)), 2 * one_pack);
    assert!(cache.lookup(source(1), ColumnKey::Derived(1)).unwrap().is_none());
    assert_eq!(cache.remove_source(source(1)), 0);
    // A pack in use stays.
    assert_eq!(cache.remove_source(source(2)), 0);
    assert_eq!(cache.clear(), 0);
    assert_eq!(bits(&held).len(), 50);
    drop(held);
    assert_eq!(cache.clear(), one_pack);
    assert_eq!(cache.stats().packs, 0);
    assert_eq!(cache.stats().windows.entries, 0);
    assert!(packs(dir.path()).is_empty());
    // Only the marker is left, and the cache still works.
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(bits(&derived(&cache, 1, 1, 50)).len(), 50);
}

#[test]
fn threads_asking_for_the_same_columns_share_one_build() {
    let dir = TempDir::new("threads");
    let budget = MemoryBudget::new(32 << 20);
    let cache = open(&dir, config(1000), &budget);
    let path = fixture("cytek_xp5_fcs3.0_int24.fcs");
    let file = FcsFile::open(&path).unwrap();
    let source = SourceId::of(&file).unwrap();
    let expected: Vec<Vec<u64>> = (0..4).map(|p| reader_bits(&file, p)).collect();

    std::thread::scope(|scope| {
        for t in 0..8 {
            let (cache, path, expected) = (&cache, &path, &expected);
            scope.spawn(move || {
                let file = FcsFile::open(path).unwrap();
                // Half the threads ask for the columns in another order.
                let params: [usize; 4] = if t % 2 == 0 { [0, 1, 2, 3] } else { [3, 2, 1, 0] };
                let columns = cache.columns(&file, source, &params).unwrap();
                for (param, column) in params.iter().zip(&columns) {
                    assert_eq!(&bits(column), &expected[*param]);
                }
            });
        }
    });
    let stats = cache.stats();
    assert_eq!((stats.columns_built, stats.packs), (4, 1));
    assert_eq!(stats.columns_reused, 28);
    assert!(budget.stats().peak <= 32 << 20);
}

#[test]
fn a_data_set_without_events_has_columns_without_windows() {
    let dir = TempDir::new("empty");
    let cache = open(&dir, config(100), &MemoryBudget::default());
    let file = open_bytes(int_fcs(&[("A", 1024, vec![]), ("B", 1024, vec![])]));
    assert_eq!(file.event_count(), 0);
    let source = SourceId::of(&file).unwrap();
    let columns = cache.columns(&file, source, &[0, 1]).unwrap();
    assert!(columns[0].is_empty());
    assert_eq!(columns[1].window_count(), 0);
    assert_eq!(columns[0].windows().count(), 0);
    let mut none = Vec::new();
    columns[0].read_into(0..0, &mut none).unwrap();
    assert!(none.is_empty());
    assert!(matches!(columns[0].window(0), Err(CacheError::Invalid(_))));
    assert!(matches!(
        cache.column(&file, source, 2),
        Err(CacheError::Invalid(_))
    ));
    // The pack is found again.
    drop(columns);
    assert_eq!(cache.columns(&file, source, &[1]).unwrap().len(), 1);
    assert_eq!(cache.stats().columns_built, 2);
}

#[test]
fn a_pack_too_large_to_assemble_in_memory_is_streamed() {
    let events = 100_000usize;
    let narrow: Vec<f32> = (0..events).map(|i| (i as f32).sin()).collect();
    let wide: Vec<f64> = (0..events).map(|i| (i as f64).sqrt() - 100.0).collect();
    let last: Vec<f32> = (0..events).map(|i| -(i as f32)).collect();
    let specs = [
        (ColumnKey::Derived(1), ValueType::F32),
        (ColumnKey::Derived(2), ValueType::F64),
        (ColumnKey::Derived(3), ValueType::F32),
    ];
    // The pack is 1.6 MB, and a build may use an eighth of the budget, so
    // neither budget lets it be held whole. The first gives each column a
    // write buffer of 42 KiB, the second the smallest buffer of 16 KiB.
    for limit in [1 << 20, 100 << 10] {
        let dir = TempDir::new("stream");
        let budget = MemoryBudget::new(limit);
        let cache = open(&dir, config(1000), &budget);
        let mut builder = cache
            .builder(SourceId::from_bytes([1; 16]), events as u64, &specs)
            .unwrap();
        // Uneven pieces, so buffers fill in the middle of a push.
        let mut at = 0;
        for piece in [1usize, 4095, 4097, 70_000, 21_807] {
            builder.push_f32(0, &narrow[at..at + piece]).unwrap();
            builder.push_f64(1, &wide[at..at + piece]).unwrap();
            at += piece;
        }
        assert_eq!(at, events);
        builder.push_f32(2, &last).unwrap();
        let columns = builder.finish().unwrap();
        // The buffers are given back. The pack's directory stays charged.
        assert!((512..1024).contains(&budget.used()), "used {}", budget.used());

        let stored = |column: &Column| {
            let mut out = Vec::new();
            column.read_into(0..events as u64, &mut out).unwrap();
            out
        };
        assert_eq!(
            stored(&columns[0]),
            narrow.iter().map(|v| f64::from(*v)).collect::<Vec<_>>()
        );
        assert_eq!(stored(&columns[1]), wide);
        assert_eq!(
            stored(&columns[2]),
            last.iter().map(|v| f64::from(*v)).collect::<Vec<_>>()
        );
        assert_eq!(cache.stats().disk_bytes, 64 + 3 * 40 + 16 * events as u64);
        assert!(budget.stats().peak <= limit);
    }
}
