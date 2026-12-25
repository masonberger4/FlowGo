//! Automatic autofluorescence removal with files and the event cache:
//! signatures are found from the cells of an unstained file, and the
//! per-cell fit is stored as derived columns that hold exactly what the
//! arithmetic gives and are reused while nothing about it changes.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_cache::{CacheConfig, Column, ColumnKey, EventCache, MemoryBudget, SourceId, ValueType, Values};
use flowgo_comp::autofluor::{
    AF_INDEX_OUTPUT, AF_OUTPUT, AfFit, AfModel, AfOptions, AfSignature, AfUnmixer, UnstainedEvents,
};
use flowgo_comp::{CompError, EventMask, Output, SpilloverMatrix, Unmixer};
use flowgo_fcs::FcsFile;

/// A folder that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flowgo-af-test-{name}-{}-{}",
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

/// Repeatable numbers between 0 and 1.
struct Random(u64);

impl Random {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Roughly bell-shaped around zero, with a spread of about 1.
    fn noise(&mut self) -> f64 {
        (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
    }
}

const PARAMETERS: [&str; 8] = ["FSC-A", "V1-A", "V2-A", "B1-A", "B2-A", "B3-A", "R1-A", "Time"];
const DETECTORS: [&str; 6] = ["V1-A", "V2-A", "B1-A", "B2-A", "B3-A", "R1-A"];

/// Two kinds of autofluorescence, and something that is not a cell.
const GLOWS: [[f64; 6]; 2] = [[1.0, 0.6, 0.3, 0.1, 0.05, 0.02], [0.05, 0.1, 0.3, 0.6, 1.0, 0.4]];
const DEBRIS: [f64; 6] = [0.0, 0.0, 0.1, 0.0, 0.2, 1.0];

/// Two stains.
const STAINS: [[f64; 6]; 2] = [[0.1, 1.0, 0.4, 0.0, 0.0, 0.0], [0.0, 0.0, 0.2, 1.0, 0.3, 0.0]];

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

/// The columns of a file with `events` cells that glow, every fifth event
/// being debris with little scatter. With `stained`, the cells carry the
/// two stains as well. Returns the amounts of the stains too.
fn sample(events: usize, seed: u64, stained: bool) -> (Vec<Vec<f32>>, Vec<[f64; 2]>) {
    let mut random = Random(seed);
    let mut columns = vec![Vec::new(); PARAMETERS.len()];
    let mut amounts = Vec::with_capacity(events);
    for event in 0..events {
        let debris = event % 5 == 4;
        let shape = if debris { &DEBRIS } else { &GLOWS[event % 2] };
        let glow = 300.0 + 3000.0 * random.unit();
        let stain = if stained && !debris {
            [2000.0 * random.unit(), 6000.0 * random.unit()]
        } else {
            [0.0, 0.0]
        };
        columns[0].push(if debris {
            2000.0
        } else {
            60_000.0 + 20_000.0 * random.unit()
        } as f32);
        for j in 0..6 {
            columns[1 + j].push(
                (glow * shape[j] + stain[0] * STAINS[0][j] + stain[1] * STAINS[1][j] + 4.0 * random.noise())
                    as f32,
            );
        }
        columns[7].push(event as f32);
        amounts.push(stain);
    }
    (columns, amounts)
}

fn stains() -> SpilloverMatrix {
    SpilloverMatrix::spectral(
        "stains",
        vec![Output::labelled("V2-A", "BV421"), Output::labelled("B2-A", "PE")],
        names(&DETECTORS),
        STAINS.concat(),
    )
    .unwrap()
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

fn cosine(a: &[f64], b: &[f64]) -> f64 {
    let dot = |x: &[f64], y: &[f64]| x.iter().zip(y).map(|(p, q)| p * q).sum::<f64>();
    dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
}

/// The cells of an unstained file: everything with enough scatter.
fn cells(file: &FcsFile<fs::File>) -> EventMask {
    let scatter = file.read_column::<f64>(0).unwrap();
    EventMask::from_fn(scatter.len() as u64, |event| scatter[event as usize] > 10_000.0)
}

struct Fixture {
    _dir: TempDir,
    cache: EventCache,
    unstained: FcsFile<fs::File>,
    file: FcsFile<fs::File>,
    source: SourceId,
    /// The amounts of the two stains in each event of `file`.
    amounts: Vec<[f64; 2]>,
}

const EVENTS: usize = 100_000;

/// An unstained file, a stained file large enough to be read in several
/// blocks, and a cache whose windows are small enough that every column
/// has several.
fn fixture(name: &str) -> Fixture {
    let dir = TempDir::new(name);
    let unstained_path = dir.path().join("unstained.fcs");
    write_fcs(&unstained_path, &PARAMETERS, &sample(30_000, 3, false).0);
    let path = dir.path().join("sample.fcs");
    let (columns, amounts) = sample(EVENTS, 5, true);
    write_fcs(&path, &PARAMETERS, &columns);
    let mut config = CacheConfig::default();
    config.window_events = 30_000;
    let cache = EventCache::open(dir.path().join("cache"), config, &MemoryBudget::default()).unwrap();
    let file = FcsFile::open(&path).unwrap();
    let source = SourceId::of(&file).unwrap();
    Fixture {
        _dir: dir,
        cache,
        unstained: FcsFile::open(&unstained_path).unwrap(),
        file,
        source,
        amounts,
    }
}

fn model(f: &Fixture) -> AfModel {
    let mut events = UnstainedEvents::new(&names(&DETECTORS)).unwrap();
    events
        .push_file(&f.unstained, Some(&cells(&f.unstained)))
        .unwrap();
    AfModel::discover(&events, &AfOptions::default()).unwrap()
}

/// What the unmixer gives for the whole file, computed in memory.
fn in_memory(unmixer: &AfUnmixer, file: &FcsFile<fs::File>) -> Vec<Vec<f64>> {
    let raw: Vec<Vec<f64>> = unmixer
        .inputs()
        .iter()
        .map(|param| file.read_column::<f64>(*param).unwrap())
        .collect();
    let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
    unmixer.apply(&columns).unwrap()
}

#[test]
fn signatures_are_found_from_the_cells_of_an_unstained_file() {
    let f = fixture("discover");
    let mask = cells(&f.unstained);
    assert_eq!(mask.count(), 24_000);

    let mut events = UnstainedEvents::new(&names(&DETECTORS)).unwrap();
    assert_eq!(
        events.push_file(&f.unstained, Some(&mask)).unwrap(),
        UnstainedEvents::DEFAULT_LIMIT
    );
    // The values are those of the file, for the cells only, at even steps.
    let first = events.event(0).unwrap().to_vec();
    let v1 = f.unstained.read_column::<f64>(1).unwrap();
    let r1 = f.unstained.read_column::<f64>(6).unwrap();
    assert_eq!((first[0], first[5]), (v1[1], r1[1]));
    let found = AfModel::discover(&events, &AfOptions::default()).unwrap();
    assert_eq!(found.signatures().len(), 2);
    for glow in &GLOWS {
        let closest = found
            .signatures()
            .iter()
            .map(|s| cosine(&s.signal, glow))
            .fold(0.0, f64::max);
        assert!(closest > 0.9999, "closest cosine {closest}");
    }

    // Without the selection, the debris is one more kind of glow.
    let mut everything = UnstainedEvents::new(&names(&DETECTORS))
        .unwrap()
        .with_limit(50_000);
    assert_eq!(everything.push_file(&f.unstained, None).unwrap(), 30_000);
    let with_debris = AfModel::discover(&everything, &AfOptions::default()).unwrap();
    assert_eq!(with_debris.signatures().len(), 3);
    assert!(
        with_debris
            .signatures()
            .iter()
            .any(|s| cosine(&s.signal, &DEBRIS) > 0.999)
    );

    // A second file adds to the first.
    assert_eq!(everything.push_file(&f.file, None).unwrap(), 50_000);
    assert_eq!(everything.len(), 80_000);

    // A selection for another file, and detectors the file does not have.
    assert!(matches!(
        events.push_file(&f.unstained, Some(&EventMask::all(5))),
        Err(CompError::Invalid(_))
    ));
    let mut other = UnstainedEvents::new(&names(&["V1-A", "YG1-A"])).unwrap();
    assert!(matches!(
        other.push_file(&f.unstained, None),
        Err(CompError::Mismatch(_))
    ));
}

#[test]
fn per_cell_columns_hold_what_the_arithmetic_gives() {
    let f = fixture("columns");
    let unmixer = AfUnmixer::for_file(&stains(), &model(&f), &f.file).unwrap();
    assert_eq!(
        unmixer.output_names(),
        ["Comp-V2-A", "Comp-B2-A", AF_OUTPUT, AF_INDEX_OUTPUT]
    );
    assert_eq!(unmixer.inputs(), [1, 2, 3, 4, 5, 6]);

    let columns = unmixer.columns(&f.cache, &f.file, f.source).unwrap();
    let want = in_memory(&unmixer, &f.file);
    assert_eq!(columns.len(), 4);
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
    // The raw detectors were read from the file, not copied into the cache.
    assert!(
        f.cache
            .lookup(f.source, ColumnKey::Parameter(3))
            .unwrap()
            .is_none()
    );

    // The stains of the cells come out as they went in.
    let plain = Unmixer::for_file(&stains(), &f.file).unwrap();
    let raw: Vec<Vec<f64>> = plain
        .inputs()
        .iter()
        .map(|param| f.file.read_column::<f64>(*param).unwrap())
        .collect();
    let without = plain
        .apply(&raw.iter().map(Vec::as_slice).collect::<Vec<_>>())
        .unwrap();
    for output in 0..2 {
        let error = |values: &[f64]| {
            let cells: Vec<f64> = values
                .iter()
                .zip(&f.amounts)
                .enumerate()
                .filter(|(event, _)| event % 5 != 4)
                .map(|(_, (v, stain))| (v - stain[output]).powi(2))
                .collect();
            (cells.iter().sum::<f64>() / cells.len() as f64).sqrt()
        };
        let (removed, left_in) = (error(&want[output]), error(&without[output]));
        assert!(removed < 12.0, "error {removed} with the glow removed");
        assert!(left_in > 20.0 * removed, "{left_in} against {removed}");
    }
    // Every cell was given the signature of its own glow.
    let index = &want[3];
    let first_kind = index[0];
    assert!(first_kind > 0.0);
    let agree = (0..EVENTS)
        .filter(|event| event % 5 != 4)
        .filter(|event| (index[*event] == first_kind) == (event % 2 == 0))
        .count();
    assert!(agree > 79_900, "{agree} of 80000 cells");
}

#[test]
fn per_cell_columns_can_be_stored_in_64_bits() {
    let f = fixture("wide");
    let unmixer = AfUnmixer::for_file(&stains(), &model(&f), &f.file).unwrap();
    let columns = unmixer
        .columns_as(&f.cache, &f.file, f.source, ValueType::F64)
        .unwrap();
    let want = in_memory(&unmixer, &f.file);
    for (column, want) in columns.iter().zip(&want) {
        assert_eq!(column.value_type(), ValueType::F64);
        let got = read_f64(column);
        assert!(got.iter().zip(want).all(|(g, w)| g.to_bits() == w.to_bits()));
    }
}

#[test]
fn per_cell_columns_are_reused_until_something_changes() {
    let f = fixture("reuse");
    let found = model(&f);
    let first = AfUnmixer::for_file(&stains(), &found, &f.file).unwrap();
    let before = first.columns(&f.cache, &f.file, f.source).unwrap();
    assert_eq!(f.cache.stats().columns_built, 4);

    // The same matrix and model again, under other names: nothing is
    // computed.
    let mut renamed = stains();
    renamed.name = "renamed".into();
    renamed.prefix = "Fixed-".into();
    let again = AfUnmixer::for_file(&renamed, &found, &f.file).unwrap();
    assert_eq!(again.output_names()[0], "Fixed-V2-A");
    let reused = again.columns(&f.cache, &f.file, f.source).unwrap();
    assert_eq!(f.cache.stats().columns_built, 4);
    for (a, b) in before.iter().zip(&reused) {
        assert_eq!(a.key(), b.key());
    }

    // Another way of fitting gives other columns, all of them.
    let one = first.clone().with_fit(AfFit::One);
    for output in 0..4 {
        assert_ne!(
            one.column_key(output, ValueType::F32),
            first.column_key(output, ValueType::F32)
        );
    }
    let fitted_one = one.columns(&f.cache, &f.file, f.source).unwrap();
    assert_eq!(f.cache.stats().columns_built, 8);
    let want = in_memory(&one, &f.file);
    for (column, want) in fitted_one.iter().zip(&want) {
        let got = read_f32(column);
        assert!(
            got.iter()
                .zip(want)
                .all(|(g, w)| g.to_bits() == (*w as f32).to_bits())
        );
    }

    // A changed signature changes which signature an event gets, and so
    // every output.
    let changed = AfModel::from_signatures(
        found.detectors(),
        found
            .signatures()
            .iter()
            .enumerate()
            .map(|(at, s)| {
                let mut signal = s.signal.clone();
                if at == 0 {
                    signal[5] += 0.05;
                }
                AfSignature { signal, ..s.clone() }
            })
            .collect(),
    )
    .unwrap();
    let edited = AfUnmixer::for_file(&stains(), &changed, &f.file).unwrap();
    for output in 0..4 {
        assert_ne!(
            edited.column_key(output, ValueType::F32),
            first.column_key(output, ValueType::F32)
        );
    }
    edited.columns(&f.cache, &f.file, f.source).unwrap();
    assert_eq!(f.cache.stats().columns_built, 12);

    // An unmixer made for another file layout is refused.
    let short = AfUnmixer::new(
        &stains(),
        &found,
        &["x", "y", "V1-A", "V2-A", "B1-A", "B2-A", "B3-A", "z", "R1-A"],
    )
    .unwrap();
    assert!(matches!(
        short.columns(&f.cache, &f.file, f.source),
        Err(CompError::Mismatch(_))
    ));
}

#[test]
fn many_cells_are_searched_in_part_and_all_counted() {
    // 90,000 cells of three kinds, the rarest one in a hundred, are more than
    // the search looks at.
    let detectors = names(&["D1", "D2", "D3", "D4"]);
    let kinds = [[1.0, 0.6, 0.2, 0.1], [0.2, 1.0, 0.7, 0.1], [0.1, 0.1, 0.4, 1.0]];
    let kind = |at: usize| match at % 100 {
        0 => 2,
        n if n < 40 => 1,
        _ => 0,
    };
    let mut rng = Random(7);
    let mut columns = vec![Vec::new(); 4];
    for at in 0..90_000 {
        for (column, light) in columns.iter_mut().zip(kinds[kind(at)]) {
            column.push(1000.0 * light + 20.0 * rng.noise());
        }
    }
    let slices: Vec<&[f64]> = columns.iter().map(Vec::as_slice).collect();
    let mut events = UnstainedEvents::new(&detectors).unwrap().with_limit(90_000);
    assert_eq!(events.push(&slices).unwrap(), 90_000);
    let model = AfModel::discover(&events, &AfOptions::default()).unwrap();
    let found: Vec<u64> = model.signatures().iter().map(|one| one.events).collect();
    assert_eq!(
        found,
        [54_000, 35_100, 900][..],
        "every cell is counted, not only those searched"
    );
    for (one, kind) in model.signatures().iter().zip(kinds) {
        assert!(cosine(&one.signal, &kind) > 0.9999, "{one:?}");
    }
}
