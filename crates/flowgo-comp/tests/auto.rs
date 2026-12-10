//! Automatic compensation from control files on disk, through the event
//! cache, down to compensated values of a stained sample.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::fs;
use std::path::{Path, PathBuf};

use flowgo_cache::{CacheConfig, EventCache, MemoryBudget, SourceId};
use flowgo_comp::Unmixer;
use flowgo_comp::auto::{self, AutoOptions, Channels, Control, Outcome, Role};
use flowgo_comp::controls::BuildOptions;
use flowgo_fcs::FcsFile;

/// A folder that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("flowgo-auto-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const NAMES: [&str; 7] = ["FSC-A", "SSC-A", "FITC-A", "PE-A", "APC-A", "Saturated", "Time"];
const CEILING: f32 = 262_143.0;

/// Writes a little-endian FCS 3.1 file of 32-bit floats whose parameters
/// can hold values below 262144.
fn write_fcs(path: &Path, columns: &[Vec<f32>]) {
    let events = columns[0].len();
    let data_len = events * columns.len() * 4;
    let text = |data_start: usize| {
        let mut text = format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|{}|$TOT|{}|",
            data_start,
            data_start + data_len - 1,
            NAMES.len(),
            events
        );
        for (at, name) in NAMES.iter().enumerate() {
            let n = at + 1;
            text.push_str(&format!("$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|262144|"));
        }
        text
    };
    let data_start = 58 + text(0).len();
    let text = text(data_start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        58 + text.len() - 1,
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

/// Repeatable random numbers.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (((z ^ (z >> 31)) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    fn normal(&mut self) -> f64 {
        (-2.0 * self.unit().ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }
}

const GLOW: [f64; 3] = [1.0, 0.7, 0.3];
/// Row `i` is what stain `i` looks like in the three detectors.
const DYES: [[f64; 3]; 3] = [[1.0, 0.2, 0.01], [0.05, 1.0, 0.1], [0.0, 0.02, 1.0]];
const EVENTS: usize = 12_000;

/// Cells with the given share carrying each stain. Returns the file's
/// columns and the amount of every stain on every event.
fn cells(seed: u64, shares: [f64; 3]) -> (Vec<Vec<f32>>, Vec<[f64; 3]>) {
    let mut rng = Rng(seed);
    let mut columns = vec![Vec::with_capacity(EVENTS); NAMES.len()];
    let mut amounts = Vec::with_capacity(EVENTS);
    for event in 0..EVENTS {
        let debris = rng.unit() < 0.08;
        let (size, grain, dim) = if debris {
            (
                4_000.0 + 1_200.0 * rng.normal(),
                2_500.0 + 800.0 * rng.normal(),
                0.15,
            )
        } else {
            (
                50_000.0 + 6_000.0 * rng.normal(),
                30_000.0 + 4_500.0 * rng.normal(),
                1.0,
            )
        };
        let own = dim * (300.0f64.ln() + 0.35 * rng.normal()).exp();
        let mut amount = [0.0; 3];
        for (stain, share) in shares.iter().enumerate() {
            if !debris && rng.unit() < *share {
                amount[stain] = 15_000.0 * (0.4 * rng.normal()).exp();
            }
        }
        columns[0].push(size as f32);
        columns[1].push(grain as f32);
        for detector in 0..3 {
            let clean = own * GLOW[detector] + (0..3).map(|s| amount[s] * DYES[s][detector]).sum::<f64>();
            columns[2 + detector].push((clean + (10.0 + 0.02 * clean) * rng.normal()) as f32);
        }
        columns[5].push(0.0);
        columns[6].push(event as f32);
        amounts.push(amount);
    }
    (columns, amounts)
}

#[test]
fn control_files_become_a_matrix_that_compensates_a_stained_sample() {
    let dir = TempDir::new("files");
    let cache = EventCache::open(
        dir.0.join("cache"),
        CacheConfig::default(),
        &MemoryBudget::default(),
    )
    .unwrap();
    let open = |name: &str, columns: &[Vec<f32>]| {
        let path = dir.0.join(name);
        write_fcs(&path, columns);
        let file = FcsFile::open(&path).unwrap();
        let source = SourceId::of(&file).unwrap();
        (file, source)
    };

    // A third of the PE control's stained cells went off scale in PE, which
    // would spoil its medians, and the instrument flagged some APC events.
    let (mut pe, pe_amounts) = cells(2, [0.0, 0.4, 0.0]);
    let mut off_scale = 0;
    for event in 0..EVENTS {
        if pe_amounts[event][1] > 0.0 && event % 3 == 0 {
            pe[3][event] = CEILING;
            off_scale += 1;
        }
    }
    let (mut apc, apc_amounts) = cells(3, [0.0, 0.0, 0.4]);
    let mut flagged = 0;
    for event in 0..EVENTS {
        if apc_amounts[event][2] > 0.0 && event % 4 == 0 {
            apc[4][event] = 200_000.0;
            apc[3][event] = 150_000.0;
            apc[5][event] = 1.0;
            flagged += 1;
        }
    }
    let files = [
        ("FITC.fcs", cells(1, [0.4, 0.0, 0.0]).0),
        ("PE.fcs", pe),
        ("Tube 9.fcs", cells(4, [0.0, 0.0, 0.0]).0),
        ("APC.fcs", apc),
    ];

    let mut detectors = Vec::new();
    let mut controls = Vec::new();
    for (name, columns) in &files {
        let (file, source) = open(name, columns);
        let channels = Channels::of(&file);
        assert_eq!(channels.detectors, [2, 3, 4]);
        assert_eq!(channels.scatter, Some([0, 1]));
        assert_eq!(channels.saturated, Some(5));
        detectors = channels.detectors_of(&file);
        let mut control = Control::open(&cache, &file, source, *name).unwrap();
        // The person says which tube is unstained and what the others are
        // stained with. The rest is found.
        if *name == "Tube 9.fcs" {
            control.role = Role::Unstained;
        } else {
            control.role = Role::Stain;
            control.label = Some(name.trim_end_matches(".fcs").to_string());
        }
        controls.push(control);
    }
    assert_eq!(
        controls[1].events.as_ref().unwrap().count(),
        (EVENTS - off_scale) as u64
    );
    assert_eq!(
        controls[3].events.as_ref().unwrap().count(),
        (EVENTS - flagged) as u64
    );

    let found = auto::analyze(&detectors, &controls, &AutoOptions::default()).unwrap();
    assert_eq!(found.unstained, Some(2));
    for (control, peak) in [(0, 0), (1, 1), (3, 2)] {
        let Outcome::Stain(stain) = &found.controls[control].outcome else {
            panic!("{}", found.controls[control].outcome);
        };
        assert_eq!(stain.primary, peak);
        assert!(found.controls[control].notices.is_empty());
    }
    let matrix = found
        .compensation("From controls", BuildOptions::default())
        .unwrap();
    assert_eq!(matrix.detectors(), ["FITC-A", "PE-A", "APC-A"]);
    assert_eq!(matrix.outputs()[1].label.as_deref(), Some("PE"));
    for (got, want) in matrix.values().iter().zip(DYES.iter().flatten()) {
        assert!((got - want).abs() < 0.015, "{got} against {want}");
    }

    // A sample with all three stains: compensation gives back the amount of
    // each stain, on top of the cell's own glow.
    let (columns, amounts) = cells(5, [0.5, 0.5, 0.5]);
    let (file, source) = open("sample.fcs", &columns);
    let unmixer = Unmixer::for_file(&matrix, &file).unwrap();
    let compensated = unmixer.columns(&cache, &file, source).unwrap();
    assert_eq!(unmixer.output_names()[1], "Comp-PE-A");
    for (stain, column) in compensated.iter().enumerate() {
        let mut values = Vec::new();
        column.read_into(0..column.len(), &mut values).unwrap();
        let mut worst = 0.0f64;
        for (value, amount) in values.iter().zip(&amounts) {
            let allowed = 1_500.0 + 0.08 * amount.iter().sum::<f64>();
            worst = worst.max((value - amount[stain]).abs() / allowed);
        }
        assert!(worst < 1.0, "stain {stain}: off by {worst} of what is allowed");
    }
}
