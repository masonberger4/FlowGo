//! Compensation and unmixing through the event cache: derived columns hold
//! exactly what the arithmetic gives, are reused while the matrix stays the
//! same, and are computed again when it changes.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_cache::{CacheConfig, Column, ColumnKey, EventCache, MemoryBudget, SourceId, ValueType, Values};
use flowgo_comp::controls::{self, Autofluorescence, BuildOptions, StainControl};
use flowgo_comp::{CompError, EventMask, Output, SpilloverMatrix, Unmixer, flowjo, keyword};
use flowgo_fcs::FcsFile;

/// A folder that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flowgo-comp-test-{name}-{}-{}",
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

/// Repeatable values that look like detector signals: mostly small, some
/// large, a few below zero.
fn signal(seed: u64, events: usize) -> Vec<f32> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..events)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let unit = (state >> 11) as f64 / (1u64 << 53) as f64;
            (unit.powi(4) * 250_000.0 - 150.0) as f32
        })
        .collect()
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

fn read_f32(column: &Column) -> Vec<f32> {
    let mut out = Vec::new();
    for window in column.windows() {
        match window.unwrap().values() {
            Values::F32(values) => out.extend_from_slice(values),
            Values::F64(_) => panic!("the column is not 32-bit"),
        }
    }
    out
}

fn read_f64(column: &Column) -> Vec<f64> {
    let mut out = Vec::new();
    column.read_into(0..column.len(), &mut out).unwrap();
    out
}

/// What the unmixer gives for the whole file, computed in memory.
fn in_memory(unmixer: &Unmixer, file: &FcsFile<fs::File>) -> Vec<Vec<f64>> {
    let raw: Vec<Vec<f64>> = unmixer
        .inputs()
        .iter()
        .map(|param| file.read_column::<f64>(*param).unwrap())
        .collect();
    let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
    unmixer.apply(&columns).unwrap()
}

const PARAMETERS: [&str; 8] = ["FSC-A", "V1-A", "V2-A", "B1-A", "B2-A", "B3-A", "R1-A", "Time"];
const EVENTS: usize = 100_000;

struct Fixture {
    _dir: TempDir,
    cache: EventCache,
    file: FcsFile<fs::File>,
    source: SourceId,
}

/// A file large enough to be read in several blocks, and a cache whose
/// windows are small enough that every column has several.
fn fixture(name: &str) -> Fixture {
    let dir = TempDir::new(name);
    let path = dir.path().join("sample.fcs");
    let columns: Vec<Vec<f32>> = (0..PARAMETERS.len())
        .map(|p| signal(p as u64 + 1, EVENTS))
        .collect();
    write_fcs(&path, &PARAMETERS, &columns);
    let mut config = CacheConfig::default();
    config.window_events = 30_000;
    let cache = EventCache::open(dir.path().join("cache"), config, &MemoryBudget::default()).unwrap();
    let file = FcsFile::open(&path).unwrap();
    assert_eq!(file.event_count(), EVENTS as u64);
    let source = SourceId::of(&file).unwrap();
    Fixture {
        _dir: dir,
        cache,
        file,
        source,
    }
}

fn spectral() -> SpilloverMatrix {
    SpilloverMatrix::spectral(
        "spectral",
        vec![
            Output::labelled("B1-A", "FITC"),
            Output::labelled("B3-A", "PE"),
            Output::labelled("V1-A", "AF"),
        ],
        names(&["V1-A", "V2-A", "B1-A", "B2-A", "B3-A", "R1-A"]),
        vec![
            0.02, 0.05, 1.0, 0.45, 0.12, 0.0, //
            0.0, 0.01, 0.08, 0.5, 1.0, 0.2, //
            1.0, 0.7, 0.4, 0.25, 0.1, 0.03,
        ],
    )
    .unwrap()
}

fn compensation() -> SpilloverMatrix {
    // R1 neither spills nor receives, so its row of the inverse does not
    // depend on the other coefficients.
    SpilloverMatrix::compensation(
        "compensation",
        names(&["B1-A", "B3-A", "R1-A"]),
        vec![1.0, 0.2, 0.0, 0.05, 1.0, 0.0, 0.0, 0.0, 1.0],
    )
    .unwrap()
}

#[test]
fn unmixed_columns_hold_what_the_arithmetic_gives() {
    let f = fixture("unmixed");
    let unmixer = Unmixer::for_file(&spectral(), &f.file).unwrap();
    assert_eq!(unmixer.output_names(), ["Comp-B1-A", "Comp-B3-A", "Comp-V1-A"]);
    assert_eq!(unmixer.inputs(), [1, 2, 3, 4, 5, 6]);

    let columns = unmixer.columns(&f.cache, &f.file, f.source).unwrap();
    let want = in_memory(&unmixer, &f.file);
    assert_eq!(columns.len(), 3);
    for (column, want) in columns.iter().zip(&want) {
        assert_eq!(column.len(), EVENTS as u64);
        assert_eq!(column.value_type(), ValueType::F32);
        assert!(matches!(column.key(), ColumnKey::Derived(_)));
        let got = read_f32(column);
        assert!(
            got.iter()
                .zip(want)
                .all(|(g, w)| g.to_bits() == (*w as f32).to_bits())
        );
    }
    // The values are not trivial: the fit differs from the raw detector.
    let raw = f.file.read_column::<f64>(3).unwrap();
    assert!(want[0].iter().zip(&raw).any(|(w, r)| (w - r).abs() > 1.0));
    // The raw detectors were read from the file, not copied into the cache.
    assert!(
        f.cache
            .lookup(f.source, ColumnKey::Parameter(3))
            .unwrap()
            .is_none()
    );
}

#[test]
fn columns_can_be_stored_in_64_bits() {
    let f = fixture("wide");
    let unmixer = Unmixer::for_file(&spectral(), &f.file).unwrap();
    let columns = unmixer
        .columns_as(&f.cache, &f.file, f.source, ValueType::F64)
        .unwrap();
    let want = in_memory(&unmixer, &f.file);
    for (column, want) in columns.iter().zip(&want) {
        assert_eq!(column.value_type(), ValueType::F64);
        let got = read_f64(column);
        assert!(got.iter().zip(want).all(|(g, w)| g.to_bits() == w.to_bits()));
    }
    // The two widths are different columns.
    assert_ne!(
        unmixer.column_key(0, ValueType::F32),
        unmixer.column_key(0, ValueType::F64)
    );
    assert!(
        unmixer
            .cached(&f.cache, f.source, ValueType::F32)
            .unwrap()
            .iter()
            .all(Option::is_none)
    );
    assert!(
        unmixer
            .cached(&f.cache, f.source, ValueType::F64)
            .unwrap()
            .iter()
            .all(Option::is_some)
    );
}

#[test]
fn columns_are_reused_until_the_matrix_changes() {
    let f = fixture("reuse");
    let mut matrix = compensation();
    let first = Unmixer::for_file(&matrix, &f.file).unwrap();
    let before = first.columns(&f.cache, &f.file, f.source).unwrap();
    assert_eq!(f.cache.stats().columns_built, 3);

    // The same matrix again, as a new unmixer: nothing is computed.
    let again = Unmixer::for_file(&matrix, &f.file).unwrap();
    assert_eq!(again, first);
    let reused = again.columns(&f.cache, &f.file, f.source).unwrap();
    assert_eq!(f.cache.stats().columns_built, 3);
    for (a, b) in before.iter().zip(&reused) {
        assert_eq!(a.key(), b.key());
    }

    // A name is not part of the computation.
    matrix.name = "renamed".into();
    matrix.prefix = "Fixed-".into();
    let renamed = Unmixer::for_file(&matrix, &f.file).unwrap();
    assert_eq!(renamed.output_names(), ["Fixed-B1-A", "Fixed-B3-A", "Fixed-R1-A"]);
    renamed.columns(&f.cache, &f.file, f.source).unwrap();
    assert_eq!(f.cache.stats().columns_built, 3);

    // Edit the spillover of B1 into B3. Both of those outputs change, and
    // R1, which the edit does not touch, is reused.
    matrix.set_value(0, 1, 0.3).unwrap();
    let edited = Unmixer::for_file(&matrix, &f.file).unwrap();
    assert_ne!(
        edited.column_key(0, ValueType::F32),
        first.column_key(0, ValueType::F32)
    );
    assert_ne!(
        edited.column_key(1, ValueType::F32),
        first.column_key(1, ValueType::F32)
    );
    assert_eq!(
        edited.column_key(2, ValueType::F32),
        first.column_key(2, ValueType::F32)
    );
    let cached = edited.cached(&f.cache, f.source, ValueType::F32).unwrap();
    assert_eq!(
        cached.iter().map(Option::is_some).collect::<Vec<_>>(),
        [false, false, true]
    );

    let after = edited.columns(&f.cache, &f.file, f.source).unwrap();
    assert_eq!(f.cache.stats().columns_built, 5);
    let want = in_memory(&edited, &f.file);
    for (column, want) in after.iter().zip(&want) {
        let got = read_f32(column);
        assert!(
            got.iter()
                .zip(want)
                .all(|(g, w)| g.to_bits() == (*w as f32).to_bits())
        );
    }
    assert_ne!(read_f32(&after[0]), read_f32(&before[0]));
    assert_eq!(read_f32(&after[2]), read_f32(&before[2]));

    // The old matrix's columns are still there for anyone who holds them.
    assert_eq!(read_f32(&before[0]).len(), EVENTS);
}

#[test]
fn compensation_recovers_stains_mixed_into_a_file() {
    // Two stains with known amounts per event, mixed into two detectors.
    let dir = TempDir::new("recover");
    let path = dir.path().join("mixed.fcs");
    let fitc = signal(11, 20_000);
    let pe = signal(12, 20_000);
    let b1: Vec<f32> = fitc.iter().zip(&pe).map(|(a, b)| a + 0.05 * b).collect();
    let b3: Vec<f32> = fitc.iter().zip(&pe).map(|(a, b)| 0.2 * a + b).collect();
    write_fcs(&path, &["B1-A", "B3-A"], &[b1, b3]);
    let cache = EventCache::open(
        dir.path().join("cache"),
        CacheConfig::default(),
        &MemoryBudget::default(),
    )
    .unwrap();
    let file = FcsFile::open(&path).unwrap();
    let source = SourceId::of(&file).unwrap();
    let matrix =
        SpilloverMatrix::compensation("m", names(&["B1-A", "B3-A"]), vec![1.0, 0.2, 0.05, 1.0]).unwrap();
    let columns = Unmixer::for_file(&matrix, &file)
        .unwrap()
        .columns(&cache, &file, source)
        .unwrap();
    for (column, truth) in columns.iter().zip([&fitc, &pe]) {
        for (got, want) in read_f32(column).iter().zip(truth) {
            // The mixing itself was rounded to 32 bits.
            assert!(
                (got - want).abs() <= 0.05 + want.abs() * 1e-5,
                "{got} against {want}"
            );
        }
    }
}

#[test]
fn an_unmixer_for_another_file_layout_is_refused() {
    let f = fixture("layout");
    let far = Unmixer::new(
        &compensation(),
        &["a", "b", "c", "d", "e", "f", "g", "h", "B1-A", "B3-A", "R1-A"],
    )
    .unwrap();
    let error = far.columns(&f.cache, &f.file, f.source).unwrap_err();
    assert!(matches!(error, CompError::Mismatch(_)), "{error}");
    assert_eq!(f.cache.stats().columns_built, 0);
}

#[test]
fn the_matrix_stored_in_an_fcs_file_is_applied() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public/fortessa_fcs3.0_float_be.fcs");
    let file = FcsFile::open(&path).unwrap();
    let matrix = keyword::acquisition_matrix(&file)
        .unwrap()
        .expect("the file has a SPILL keyword");
    assert_eq!(matrix.name, keyword::ACQUISITION_NAME);
    assert!(matrix.outputs().len() >= 2);
    assert_eq!(matrix.outputs().len(), matrix.detectors().len());
    assert!(!matrix.is_identity());

    let unmixer = Unmixer::for_file(&matrix, &file).unwrap();
    assert!(unmixer.skipped().is_empty());
    assert!(
        unmixer
            .output_names()
            .iter()
            .all(|name| name.starts_with("Comp-"))
    );

    let dir = TempDir::new("fortessa");
    let cache = EventCache::open(dir.path(), CacheConfig::default(), &MemoryBudget::default()).unwrap();
    let source = SourceId::of(&file).unwrap();
    let columns = unmixer.columns(&cache, &file, source).unwrap();
    let want = in_memory(&unmixer, &file);
    for (column, want) in columns.iter().zip(&want) {
        let got = read_f32(column);
        assert_eq!(got.len(), file.event_count() as usize);
        assert!(
            got.iter()
                .zip(want)
                .all(|(g, w)| g.to_bits() == (*w as f32).to_bits())
        );
    }

    // Written the way FlowJo writes matrices and read back, it is the same
    // matrix and asks for the same columns.
    let mut read_back = flowjo::read_matrix(&flowjo::write_matrix(&matrix)).unwrap();
    assert_eq!(read_back, matrix);
    read_back.name = "From FlowJo".into();
    let same = Unmixer::for_file(&read_back, &file).unwrap();
    assert!(
        same.cached(&cache, source, ValueType::F32)
            .unwrap()
            .iter()
            .all(Option::is_some)
    );
}

/// A matrix built from single-stain control files, with cells as controls,
/// then used to unmix a fully stained file.
#[test]
fn a_matrix_built_from_control_files_unmixes_a_stained_sample() {
    let dir = TempDir::new("controls");
    let cache = EventCache::open(
        dir.path().join("cache"),
        CacheConfig::default(),
        &MemoryBudget::default(),
    )
    .unwrap();
    let detectors = ["V1-A", "V2-A", "B1-A", "B2-A", "B3-A", "R1-A"];
    let dye_a = [0.05f32, 0.1, 1.0, 0.6, 0.2, 0.0];
    let dye_b = [0.0f32, 0.02, 0.1, 0.5, 1.0, 0.3];
    let glow = [1.0f32, 0.8, 0.5, 0.3, 0.1, 0.05];
    let events = 4_000;
    // Every cell glows a little differently. `amount` gives the stain on
    // each cell.
    let cells = |amount_a: &dyn Fn(usize) -> f32, amount_b: &dyn Fn(usize) -> f32| -> Vec<Vec<f32>> {
        (0..6)
            .map(|j| {
                (0..events)
                    .map(|e| {
                        let af = 300.0 + (e % 7) as f32 * 20.0;
                        amount_a(e) * dye_a[j] + amount_b(e) * dye_b[j] + af * glow[j]
                    })
                    .collect()
            })
            .collect()
    };
    let none = |_: usize| 0.0f32;
    // Three in four cells of each control took up the stain.
    let stained_a = |e: usize| {
        if e % 4 == 0 {
            0.0
        } else {
            20_000.0 + (e % 11) as f32 * 500.0
        }
    };
    let stained_b = |e: usize| {
        if e % 4 == 0 {
            0.0
        } else {
            9_000.0 + (e % 13) as f32 * 300.0
        }
    };

    let open = |name: &str, columns: Vec<Vec<f32>>| {
        let path = dir.path().join(name);
        write_fcs(&path, &detectors, &columns);
        let file = FcsFile::open(&path).unwrap();
        let source = SourceId::of(&file).unwrap();
        let columns = cache.columns(&file, source, &[0, 1, 2, 3, 4, 5]).unwrap();
        (file, source, columns)
    };
    let (_, _, control_a) = open("a.fcs", cells(&stained_a, &none));
    let (_, _, control_b) = open("b.fcs", cells(&none, &stained_b));
    let (_, _, unstained) = open("unstained.fcs", cells(&none, &none));

    // Nobody gated the controls: find the stained cells on the stain's
    // detector.
    let split_a = controls::split_stained(&control_a[2], None).unwrap();
    assert_eq!(
        split_a.positive,
        EventMask::from_fn(events as u64, |e| e % 4 != 0)
    );
    assert_eq!(
        split_a.negative,
        EventMask::from_fn(events as u64, |e| e % 4 == 0)
    );
    let split_b = controls::split_stained(&control_b[4], None).unwrap();
    assert_eq!(split_b.positive.count(), 3_000);

    let stain = |label: &str, columns: &[Column], split: &controls::Split| StainControl {
        label: label.into(),
        primary: None,
        positive: controls::medians(columns, Some(&split.positive)).unwrap(),
        negative: controls::medians(columns, Some(&split.negative)).unwrap(),
    };
    let stains = [stain("A", &control_a, &split_a), stain("B", &control_b, &split_b)];
    let af = [Autofluorescence {
        label: "Autofluorescence".into(),
        signal: controls::medians(&unstained, None).unwrap(),
    }];
    let detector_names = names(&detectors);
    let matrix = controls::build_spectral(
        "from cells",
        &detector_names,
        &stains,
        &af,
        BuildOptions::default(),
    )
    .unwrap();
    assert_eq!(matrix.output_names(), ["Comp-B1-A", "Comp-B3-A", "Comp-V1-A"]);
    for (row, truth) in [dye_a, dye_b, glow].iter().enumerate() {
        for (got, want) in matrix.row(row).unwrap().iter().zip(truth) {
            assert!(
                (got - f64::from(*want)).abs() < 1e-4,
                "row {row}: {got} against {want}"
            );
        }
    }

    // A sample with both stains on every cell.
    let amount_a = |e: usize| 1_000.0 + (e % 17) as f32 * 700.0;
    let amount_b = |e: usize| (e % 5) as f32 * 2_500.0;
    let (file, source, _) = open("sample.fcs", cells(&amount_a, &amount_b));
    let unmixer = Unmixer::for_file(&matrix, &file).unwrap();
    let columns = unmixer.columns(&cache, &file, source).unwrap();
    let (got_a, got_b, got_af) = (
        read_f32(&columns[0]),
        read_f32(&columns[1]),
        read_f32(&columns[2]),
    );
    for e in 0..events {
        let af = 300.0 + (e % 7) as f32 * 20.0;
        assert!(
            (got_a[e] - amount_a(e)).abs() < 5.0,
            "event {e}: stain A {} against {}",
            got_a[e],
            amount_a(e)
        );
        assert!(
            (got_b[e] - amount_b(e)).abs() < 5.0,
            "event {e}: stain B {} against {}",
            got_b[e],
            amount_b(e)
        );
        assert!(
            (got_af[e] - af).abs() < 5.0,
            "event {e}: glow {} against {af}",
            got_af[e]
        );
    }

    // The same controls as a compensation matrix on the two main detectors.
    let comp = controls::build_compensation("two colours", &detector_names, &stains, BuildOptions::default())
        .unwrap();
    assert_eq!(comp.detectors(), ["B1-A", "B3-A"]);
    assert!((comp.value(0, 1).unwrap() - 0.2).abs() < 1e-4);
    assert!((comp.value(1, 0).unwrap() - 0.1).abs() < 1e-4);

    // A selection made for another file is refused.
    let wrong = EventMask::all(10);
    assert!(controls::medians(&control_a, Some(&wrong)).is_err());
}
