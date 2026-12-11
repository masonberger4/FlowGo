//! Gating through the event cache: the same members as gating from memory,
//! inside the memory budget, and only what changed after an edit.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use flowgo_analysis::{AnalysisError, CacheSource, Evaluations, gate_parameters, sample_parameters};
use flowgo_cache::{CacheConfig, CacheError, ColumnKey, EventCache, MemoryBudget, SourceId, ValueType};
use flowgo_comp::{SpilloverMatrix, Unmixer};
use flowgo_fcs::FcsFile;
use flowgo_fcs::scale::flowjo_value;
use flowgo_gate::{
    Columns, EventSource, Gate, GatingTree, Interval, Population, PopulationId, Rule, Scale, Scales,
    StatRequest, Statistic,
};

const ID: fn(u64) -> PopulationId = PopulationId;
const WAIT: Duration = Duration::from_secs(5);

/// A folder that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flowgo-analysis-test-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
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

/// Writes a little-endian FCS 3.1 file of 32-bit floats.
fn write_fcs(path: &Path, names: &[&str], columns: &[Vec<f32>]) {
    let events = columns[0].len();
    let data_len = events * columns.len() * 4;
    let text = |data_start: usize| {
        let mut text = format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|{}|$TOT|{}|",
            data_start,
            data_start + data_len - 1,
            names.len(),
            events
        );
        for (at, name) in names.iter().enumerate() {
            let n = at + 1;
            text.push_str(&format!("$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|262144|"));
        }
        text
    };
    let text_start = 58;
    let data_start = text_start + text(0).len();
    let text = text(data_start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        text_start,
        text_start + text.len() - 1,
        data_start,
        data_start + data_len - 1,
        0,
        0
    )
    .into_bytes();
    bytes.extend_from_slice(text.as_bytes());
    for event in 0..events {
        for column in columns {
            bytes.extend_from_slice(&column[event].to_le_bytes());
        }
    }
    fs::write(path, bytes).unwrap();
}

/// Repeatable values spread over 0 to 200,000.
fn signal(seed: u64, events: usize) -> Vec<f32> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..events)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % 200_000) as f32
        })
        .collect()
}

fn linear(parameters: usize) -> Scales {
    let mut scales = Scales::new();
    for parameter in 0..parameters {
        scales.set(parameter, Scale::linear(0.0, 262_144.0).unwrap());
    }
    scales
}

/// Four populations: a polygon, a range under it, a rectangle beside it and
/// a boolean of the two.
fn tree(x: usize, y: usize, z: usize) -> GatingTree {
    let mut tree = GatingTree::new();
    let outline = vec![
        [20_000.0, 10_000.0],
        [150_000.0, 30_000.0],
        [180_000.0, 170_000.0],
        [40_000.0, 190_000.0],
    ];
    tree.add_gate(ID(1), "cells", None, Gate::polygon(x, y, outline))
        .unwrap();
    tree.add_gate(
        ID(2),
        "bright",
        Some(ID(1)),
        Gate::range(z, Interval::at_least(120_000.0)),
    )
    .unwrap();
    let corner = Gate::rectangle(
        x,
        z,
        Interval::below(90_000.0),
        Interval::closed(5_000.0, 150_000.0),
    );
    tree.add_gate(ID(3), "corner", None, corner).unwrap();
    tree.insert(Population {
        id: ID(4),
        name: "cells not corner".into(),
        parent: Some(ID(1)),
        rule: Rule::Not(ID(3)),
    })
    .unwrap();
    tree
}

#[test]
fn gating_from_the_cache_equals_gating_from_memory() {
    let dir = TempDir::new("equal");
    let events = 150_001;
    let columns: Vec<Vec<f32>> = (1..=3).map(|seed| signal(seed, events)).collect();
    let path = dir.path().join("sample.fcs");
    write_fcs(&path, &["FSC-A", "SSC-A", "B1-A"], &columns);
    let file = FcsFile::open(&path).unwrap();
    let id = SourceId::of(&file).unwrap();

    let tree = tree(0, 1, 2);
    let scales = linear(3);
    let memory: Vec<Vec<f64>> = file.read_columns::<f64>(&[0, 1, 2]).unwrap();
    let mut memory = Columns::new(memory).unwrap();
    let expected = tree.evaluate(&scales, &mut memory).unwrap();
    assert!(expected.count(ID(2)).unwrap() > 1000);
    let requests = [
        StatRequest::of(ID(2), Statistic::Median(2)),
        StatRequest::of(ID(4), Statistic::Mean(0)),
        StatRequest::of(ID(1), Statistic::FreqOfParent),
    ];
    let expected_statistics = expected
        .statistics(&tree, &scales, &mut memory, &requests)
        .unwrap();

    // The default windows hold the whole sample. Windows of 40,000 events
    // make every block the engine reads cross from one window to the next.
    for window_events in [1 << 20, 40_000] {
        let budget = MemoryBudget::new(8 << 20);
        let mut config = CacheConfig::default();
        config.window_events = window_events;
        let cache =
            EventCache::open(dir.path().join(format!("cache-{window_events}")), config, &budget).unwrap();
        assert_eq!(gate_parameters(&tree), [0, 1, 2]);
        let mut source =
            CacheSource::for_sample(&cache, &file, id, None, &gate_parameters(&tree), 1.0).unwrap();
        assert_eq!(source.event_count(), events as u64);

        let evaluation = tree.evaluate(&scales, &mut source).unwrap();
        for population in tree.populations() {
            assert_eq!(evaluation.count(population.id), expected.count(population.id));
            assert_eq!(evaluation.mask(population.id), expected.mask(population.id));
        }
        let statistics = evaluation
            .statistics(&tree, &scales, &mut source, &requests)
            .unwrap();
        assert_eq!(statistics, expected_statistics);
        assert!(budget.stats().peak <= budget.limit());
    }
}

#[test]
fn reads_are_checked_and_rescaled_the_way_flowjo_rescales() {
    let dir = TempDir::new("rescale");
    let budget = MemoryBudget::new(8 << 20);
    let cache = EventCache::open(dir.path(), CacheConfig::default(), &budget).unwrap();
    let id = SourceId::from_bytes([7; 16]);
    // Values like the 32-bit integers of a Bio-Rad ZE5, which FlowJo
    // divides by 10000 in single precision.
    let stored: Vec<f64> = (0..1000_u64)
        .map(|i| (i * 4_294_967 + 123_456_789) as f64)
        .collect();
    let mut builder = cache
        .builder(id, 1000, &[(ColumnKey::Parameter(0), ValueType::F64)])
        .unwrap();
    builder.push_f64(0, &stored).unwrap();
    let column = builder.finish().unwrap().remove(0);

    let mut source = CacheSource::new(id, 1000);
    source.set(3, column.clone(), 10_000.0).unwrap();
    assert!(source.has(3) && !source.has(0) && !source.has(4));
    let mut out = vec![0.0; 600];
    source.read(3, 400, &mut out).unwrap();
    for (got, stored) in out.iter().zip(&stored[400..]) {
        assert_eq!(*got, flowjo_value(*stored, 10_000.0));
        assert_ne!(*got, *stored / 10_000.0 + 1.0);
    }
    // Reads of what the source does not hold are errors.
    assert!(source.read(0, 0, &mut out).is_err());
    assert!(source.read(3, 401, &mut out).is_err());
    assert!(source.read(3, u64::MAX, &mut out).is_err());

    // The rescale is part of what identifies the values.
    let mut plain = CacheSource::new(id, 1000);
    plain.set(3, column.clone(), 1.0).unwrap();
    assert_ne!(plain.fingerprint(3), source.fingerprint(3));
    assert_ne!(source.fingerprint(3), 0);
    assert_eq!(source.fingerprint(0), 0);

    // A column of another length is not a parameter of this sample.
    let mut longer = CacheSource::new(id, 1001);
    assert!(matches!(
        longer.set(0, column, 1.0),
        Err(AnalysisError::Invalid(_))
    ));
}

#[test]
fn a_sample_larger_than_the_budget_is_gated_inside_it() {
    let dir = TempDir::new("budget");
    // Three columns of 3,000,000 events are 36 MB. The budget is 16 MiB.
    let budget = MemoryBudget::new(16 << 20);
    let cache = EventCache::open(dir.path(), CacheConfig::default(), &budget).unwrap();
    let evaluations = Evaluations::new(&budget, WAIT);
    let id = SourceId::from_bytes([9; 16]);
    let events = 3_000_000;
    let keys: Vec<(ColumnKey, ValueType)> = (0..3)
        .map(|at| (ColumnKey::Parameter(at), ValueType::F32))
        .collect();
    let mut builder = cache.builder(id, events as u64, &keys).unwrap();
    let mut memory = Vec::new();
    for (at, seed) in [11, 12, 13].into_iter().enumerate() {
        let values = signal(seed, events);
        for part in values.chunks(1 << 18) {
            builder.push_f32(at, part).unwrap();
        }
        memory.push(values.into_iter().map(f64::from).collect());
    }
    let columns = builder.finish().unwrap();
    let mut source = CacheSource::new(id, events as u64);
    for (at, column) in columns.into_iter().enumerate() {
        source.set(at, column, 1.0).unwrap();
    }

    let mut tree = tree(0, 1, 2);
    let scales = linear(3);
    budget.reset_peak();
    let (held, update) = evaluations.evaluate("big", &tree, &scales, &mut source).unwrap();
    assert_eq!(update.recomputed.len(), 4);
    let mut memory = Columns::new(memory).unwrap();
    let expected = tree.evaluate(&scales, &mut memory).unwrap();
    for population in tree.populations() {
        assert_eq!(held.count(population.id), expected.count(population.id));
    }
    drop(held);

    // An edit deep in the tree reads one parameter, not three.
    tree.set_rule(ID(2), Rule::Gate(Gate::range(2, Interval::at_least(100_000.0))))
        .unwrap();
    let (held, update) = evaluations.evaluate("big", &tree, &scales, &mut source).unwrap();
    assert_eq!(update.recomputed, [ID(2)]);
    assert_eq!(update.blocks_read, (events as u64).div_ceil(1 << 16));
    let expected = tree.evaluate(&scales, &mut memory).unwrap();
    assert_eq!(held.count(ID(2)), expected.count(ID(2)));

    let stats = budget.stats();
    assert!(
        stats.peak <= stats.limit,
        "peak {} of {}",
        stats.peak,
        stats.limit
    );
    assert!(stats.evictions > 0, "the columns cannot all have been in memory");
}

#[test]
fn evaluations_are_reused_charged_and_dropped() {
    let budget = MemoryBudget::new(4 << 20);
    let evaluations = Evaluations::new(&budget, WAIT);
    let events = 100_000;
    let columns = (1..=3)
        .map(|seed| signal(seed, events).into_iter().map(f64::from).collect())
        .collect();
    let mut source = Columns::new(columns).unwrap();
    let mut tree = tree(0, 1, 2);
    let scales = linear(3);

    assert!(evaluations.get("a").is_none());
    let (first, update) = evaluations.evaluate("a", &tree, &scales, &mut source).unwrap();
    assert_eq!((update.recomputed.len(), update.kept), (4, 0));
    assert!(budget.used() >= first.mask_bytes() && budget.used() < 2 * first.mask_bytes() + 8192);
    let (again, update) = evaluations.evaluate("a", &tree, &scales, &mut source).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(
        (update.recomputed.len(), update.kept, update.blocks_read),
        (0, 4, 0)
    );

    // An edit makes a new evaluation. The one still held stays as it was.
    tree.remove(ID(4));
    tree.add_gate(
        ID(5),
        "dim",
        Some(ID(1)),
        Gate::range(2, Interval::below(50_000.0)),
    )
    .unwrap();
    let (edited, update) = evaluations.evaluate("a", &tree, &scales, &mut source).unwrap();
    assert_eq!(
        (update.recomputed.as_slice(), update.kept),
        ([ID(5)].as_slice(), 3)
    );
    assert_eq!(**edited, tree.evaluate(&scales, &mut source).unwrap());
    assert_eq!(first.count(ID(4)), again.count(ID(4)));
    assert!(first.count(ID(5)).is_none());
    assert!(Arc::ptr_eq(&edited, &evaluations.get("a").unwrap()));

    // Samples do not share evaluations, and a forgotten one is gone.
    let (other, _) = evaluations.evaluate("b", &tree, &scales, &mut source).unwrap();
    assert!(!Arc::ptr_eq(&other, &edited));
    evaluations.forget("a");
    assert!(evaluations.get("a").is_none() && evaluations.get("b").is_some());
    evaluations.clear();
    assert!(evaluations.get("b").is_none());
    drop((first, again, edited, other));
    assert_eq!(budget.used(), 0);

    // A budget with no room is an error, not a crash, and holds nothing.
    let tiny = MemoryBudget::new(1024);
    let refused = Evaluations::new(&tiny, Duration::from_millis(10));
    assert!(matches!(
        refused.evaluate("a", &tree, &scales, &mut source),
        Err(AnalysisError::Cache(CacheError::Budget(_)))
    ));
    assert_eq!(tiny.used(), 0);
}

#[test]
fn an_edited_matrix_recomputes_only_the_gates_on_changed_outputs() {
    let dir = TempDir::new("matrix");
    let events = 70_000;
    let columns: Vec<Vec<f32>> = (21..=23).map(|seed| signal(seed, events)).collect();
    let path = dir.path().join("stained.fcs");
    write_fcs(&path, &["FSC-A", "B1-A", "B2-A"], &columns);
    let file = FcsFile::open(&path).unwrap();
    let id = SourceId::of(&file).unwrap();
    let budget = MemoryBudget::new(16 << 20);
    let cache = EventCache::open(dir.path().join("cache"), CacheConfig::default(), &budget).unwrap();
    let evaluations = Evaluations::new(&budget, WAIT);

    // B1 spills into B2, so only the compensated B2 depends on how much.
    let matrix = |spill: f64| {
        let detectors = vec!["B1-A".to_owned(), "B2-A".to_owned()];
        SpilloverMatrix::compensation("comp", detectors, vec![1.0, spill, 0.0, 1.0]).unwrap()
    };
    let unmixer = Unmixer::for_file(&matrix(0.1), &file).unwrap();
    let names = sample_parameters(&file, Some(&unmixer));
    assert_eq!(names, ["FSC-A", "B1-A", "B2-A", "Comp-B1-A", "Comp-B2-A"]);

    // Scatter, then the two compensated parameters, one under the other.
    let mut tree = GatingTree::new();
    tree.add_gate(
        ID(1),
        "scatter",
        None,
        Gate::range(0, Interval::at_least(30_000.0)),
    )
    .unwrap();
    tree.add_gate(
        ID(2),
        "B2+",
        Some(ID(1)),
        Gate::range(4, Interval::at_least(60_000.0)),
    )
    .unwrap();
    tree.add_gate(
        ID(3),
        "B1+",
        Some(ID(1)),
        Gate::range(3, Interval::at_least(60_000.0)),
    )
    .unwrap();
    tree.add_gate(
        ID(4),
        "B1+ bright",
        Some(ID(3)),
        Gate::range(0, Interval::at_least(90_000.0)),
    )
    .unwrap();
    let scales = linear(5);
    let wanted = gate_parameters(&tree);
    assert_eq!(wanted, [0, 3, 4]);

    let mut source = CacheSource::for_sample(&cache, &file, id, Some(&unmixer), &wanted, 1.0).unwrap();
    assert!(source.has(3) && !source.has(1));
    let (before, _) = evaluations.evaluate("s", &tree, &scales, &mut source).unwrap();

    let edited = Unmixer::for_file(&matrix(0.3), &file).unwrap();
    let mut source = CacheSource::for_sample(&cache, &file, id, Some(&edited), &wanted, 1.0).unwrap();
    let (after, update) = evaluations.evaluate("s", &tree, &scales, &mut source).unwrap();
    assert_eq!(update.recomputed, [ID(2)]);
    assert_eq!(update.kept, 3);
    assert_eq!(**after, tree.evaluate(&scales, &mut source).unwrap());
    assert_eq!(after.count(ID(3)), before.count(ID(3)));
    assert_ne!(after.count(ID(2)), before.count(ID(2)));

    // A position past the sample's parameters is refused.
    assert!(matches!(
        CacheSource::for_sample(&cache, &file, id, Some(&edited), &[5], 1.0),
        Err(AnalysisError::Invalid(_))
    ));
    assert!(matches!(
        CacheSource::for_sample(&cache, &file, id, None, &[3], 1.0),
        Err(AnalysisError::Invalid(_))
    ));
}

#[test]
fn derived_parameters_are_computed_once_and_follow_their_inputs() {
    use flowgo_analysis::{DERIVED_BLOCK, Formula};

    let dir = TempDir::new("derived");
    let budget = MemoryBudget::new(16 << 20);
    let cache = EventCache::open(dir.path(), CacheConfig::default(), &budget).unwrap();
    let id = SourceId::from_bytes([9; 16]);
    // More than one block, and not a whole number of blocks.
    let events = DERIVED_BLOCK * 2 + 123;
    let column = |key: u32, values: &[f64]| {
        let mut builder = cache
            .builder(id, events, &[(ColumnKey::Parameter(key), ValueType::F64)])
            .unwrap();
        builder.push_f64(0, values).unwrap();
        builder.finish().unwrap().remove(0)
    };
    let a: Vec<f64> = (0..events).map(|i| (i % 1000) as f64 * 10.0).collect();
    let b: Vec<f64> = (0..events).map(|i| (i % 7) as f64).collect();
    let (col_a, col_b) = (column(0, &a), column(1, &b));

    let names: Vec<String> = ["A", "B", "Ratio"].iter().map(|n| (*n).to_owned()).collect();
    let ratio = Formula::parse("[A] / [B]").unwrap().bind(&names).unwrap();
    let mut source = CacheSource::new(id, events);
    source.set(0, col_a.clone(), 1.0).unwrap();
    source.set(1, col_b.clone(), 1.0).unwrap();
    source.add_derived(&cache, 2, &ratio).unwrap();
    let mut out = vec![0.0; usize::try_from(events).unwrap()];
    source.read(2, 0, &mut out).unwrap();
    for (i, got) in out.iter().enumerate() {
        let want = if b[i] == 0.0 {
            0.0
        } else {
            f64::from((a[i] / b[i]) as f32)
        };
        assert_eq!(*got, want, "event {i}");
    }
    let built = cache.stats();

    // A second source finds the column in the cache.
    let mut again = CacheSource::new(id, events);
    again.set(0, col_a.clone(), 1.0).unwrap();
    again.set(1, col_b.clone(), 1.0).unwrap();
    again.add_derived(&cache, 2, &ratio).unwrap();
    assert_eq!(again.fingerprint(2), source.fingerprint(2));
    assert!(cache.stats().columns_reused > built.columns_reused);

    // Other inputs or another formula give another column.
    let mut rescaled = CacheSource::new(id, events);
    rescaled.set(0, col_a.clone(), 10_000.0).unwrap();
    rescaled.set(1, col_b.clone(), 1.0).unwrap();
    rescaled.add_derived(&cache, 2, &ratio).unwrap();
    assert_ne!(rescaled.fingerprint(2), source.fingerprint(2));
    let product = Formula::parse("[A] * [B]").unwrap().bind(&names).unwrap();
    again.add_derived(&cache, 2, &product).unwrap();
    assert_ne!(again.fingerprint(2), source.fingerprint(2));
    again.read(2, 5, &mut out[..1]).unwrap();
    assert_eq!(out[0], a[5] * b[5]);

    // A derived parameter of a derived parameter.
    let names: Vec<String> = ["A", "B", "Ratio", "Twice"]
        .iter()
        .map(|n| (*n).to_owned())
        .collect();
    let twice = Formula::parse("2 * [Ratio]").unwrap().bind(&names).unwrap();
    source.add_derived(&cache, 3, &twice).unwrap();
    source.read(3, 3, &mut out[..1]).unwrap();
    assert_eq!(out[0], 2.0 * f64::from((a[3] / b[3]) as f32));

    // An input that is not loaded is an error.
    let mut bare = CacheSource::new(id, events);
    bare.set(0, col_a, 1.0).unwrap();
    assert!(matches!(
        bare.add_derived(&cache, 2, &ratio),
        Err(AnalysisError::Invalid(_))
    ));
}
