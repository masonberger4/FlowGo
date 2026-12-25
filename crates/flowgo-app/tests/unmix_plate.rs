//! Unmixing a plate in one step: several controls of one stain are graded
//! and pooled, a weak control is said plainly, the quality figures stay
//! with the matrix, and a control map makes the next plate one step.
//! The plates are made up.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::assistant::call_tool;
use flowgo_app::{Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const NAMES: [&str; 10] = [
    "FSC-A", "FSC-H", "SSC-A", "B1-A", "B2-A", "B3-A", "B4-A", "B5-A", "B6-A", "Time",
];
const DETECTORS: usize = 6;
/// The middle of each detector's band in nanometres. The last but one is
/// where PE shines.
const BANDS: [u32; DETECTORS] = [500, 510, 520, 525, 576, 675];
const EVENTS: usize = 3_000;
/// What the cells look like on their own.
const GLOW: [f64; DETECTORS] = [0.5, 0.6, 1.0, 0.8, 0.3, 0.1];
/// The stain of the plate.
const GREEN: [f64; DETECTORS] = [1.0, 0.35, 0.1, 0.02, 0.0, 0.0];
/// Something else that one well shines with.
const OTHER: [f64; DETECTORS] = [0.0, 0.0, 0.02, 0.2, 1.0, 0.45];
const WELLS: usize = 24;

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

/// Cells of which half carry `amount` of the light `dye`, with some debris.
fn cells(seed: u64, dye: Option<(&[f64; DETECTORS], f64)>) -> Vec<Vec<f32>> {
    let mut rng = Rng(seed);
    let mut columns = vec![Vec::with_capacity(EVENTS); NAMES.len()];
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
        let mut light = GLOW.map(|glow| own * glow);
        if let Some((dye, amount)) = dye
            && !debris
            && rng.unit() < 0.5
        {
            let amount = amount * (0.4 * rng.normal()).exp();
            for (at, value) in light.iter_mut().enumerate() {
                *value += amount * dye[at];
            }
        }
        columns[0].push(size as f32);
        columns[1].push((size * (0.8 + 0.01 * rng.normal())) as f32);
        columns[2].push(grain as f32);
        for (at, clean) in light.iter().enumerate() {
            columns[3 + at].push((clean + (10.0 + 0.02 * clean) * rng.normal()) as f32);
        }
        columns[9].push(event as f32);
    }
    columns
}

/// Writes a little-endian FCS 3.1 file of 32-bit floats for one well.
fn write_fcs(path: &Path, plate: &str, well: &str, columns: &[Vec<f32>]) {
    let events = columns[0].len();
    let data_len = events * columns.len() * 4;
    let text = |start: usize| {
        let mut text = format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|{}|$TOT|{events}|$CYT|Test cytometer|\
             $PLATEID|{plate}|$WELLID|{well}|",
            start + data_len - 1,
            NAMES.len(),
        );
        for (at, name) in NAMES.iter().enumerate() {
            let n = at + 1;
            text.push_str(&format!("$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|262144|"));
            if let Some(band) = at.checked_sub(3).and_then(|detector| BANDS.get(detector)) {
                text.push_str(&format!("$P{n}L|488|$P{n}F|BP/{band}/16|"));
            }
        }
        text
    };
    let start = 58 + text(0).len();
    let text = text(start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        58 + text.len() - 1,
        start,
        start + data_len - 1,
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

struct Plates {
    session: Session,
    dir: PathBuf,
    /// The sample ids of the first plate, by well, A01 first.
    first: Vec<u64>,
    /// And of the second.
    second: Vec<u64>,
}

/// A workspace with two plates of 24 wells laid out alike. A01 to A03 are
/// bright wells of the one stain, A04 is a dim one, A05 shines with
/// something else, A06 and B01 are unstained and say so in their names,
/// and the rest are stained samples.
fn plates(name: &str) -> Plates {
    plates_at(name, 1.0)
}

/// The same plates read by detectors with this much more gain, which
/// spreads the unstained cells that much further around zero.
fn plates_at(name: &str, gain: f32) -> Plates {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-unmix-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut paths = Vec::new();
    for plate in ["Plate_001", "Plate_002"] {
        for at in 0..WELLS {
            let well = format!("{}{:02}", char::from(b'A' + (at / 6) as u8), at % 6 + 1);
            let (kind, dye): (&str, Option<(&[f64; DETECTORS], f64)>) = match at {
                3 => ("sample", Some((&GREEN, 500.0))),
                4 => ("sample", Some((&OTHER, 15_000.0))),
                5 | 6 => ("Unstained", None),
                _ => ("sample", Some((&GREEN, 15_000.0))),
            };
            let path = dir.join(format!("{plate}_{well}_{kind}.fcs"));
            let mut columns = cells(paths.len() as u64 + 1, dye);
            for value in columns[3..3 + DETECTORS].iter_mut().flatten() {
                *value *= gain;
            }
            write_fcs(&path, plate, &well, &columns);
            paths.push(path);
        }
    }
    let session = Session::new(SessionConfig::under(dir.join("app")));
    dispatch(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    )
    .unwrap();
    let mut plates = Plates {
        session,
        dir,
        first: Vec::new(),
        second: Vec::new(),
    };
    let report = plates.tool("add_samples", json!({ "paths": paths }));
    assert_eq!(report["added"].as_array().unwrap().len(), 2 * WELLS);
    let ids = |plate: &str| -> Vec<u64> {
        plates.tool("list_samples", json!({ "plate": plate }))["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row[0].as_u64().unwrap())
            .collect()
    };
    let (first, second) = (ids("Plate_001"), ids("Plate_002"));
    assert_eq!((first.len(), second.len()), (WELLS, WELLS));
    plates.first = first;
    plates.second = second;
    plates
}

impl Plates {
    fn call(&self, command: &str, arguments: Value) -> Value {
        match dispatch(&self.session, command, arguments) {
            Ok(flowgo_app::Reply::Json(value)) => value,
            Ok(_) => panic!("{command} did not answer with JSON"),
            Err(error) => panic!("{command}: {}", error.message),
        }
    }

    fn tool(&self, name: &str, arguments: Value) -> Value {
        let outcome = call_tool(&self.session, "mcp", name, arguments);
        assert!(!outcome.error, "{name}: {}", outcome.text);
        serde_json::from_str(&outcome.text).unwrap_or_else(|e| panic!("{name}: {e}: {}", outcome.text))
    }

    fn refused(&self, name: &str, arguments: Value) -> String {
        let outcome = call_tool(&self.session, "mcp", name, arguments);
        assert!(outcome.error, "{name}: {}", outcome.text);
        outcome.text
    }

    fn steps(&self) -> usize {
        self.tool("history", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["undone"] == false)
            .count()
    }

    /// The controls of a plate as the person would pick them: every well
    /// that might do for the stain, and the two unstained ones.
    fn controls(&self, ids: &[u64], stained: &[usize]) -> Value {
        let mut controls: Vec<Value> = stained
            .iter()
            .map(|at| json!({ "sample": ids[*at], "use": "stain", "stain": "Green" }))
            .collect();
        controls.push(json!({ "sample": ids[5], "use": "unstained" }));
        controls.push(json!({ "sample": ids[6], "use": "unstained" }));
        json!(controls)
    }
}

impl Drop for Plates {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn texts(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn several_controls_of_one_stain_are_graded_and_pooled() {
    let p = plates("pool");
    let preview = p.call(
        "comp.run",
        json!({
            "controls": p.controls(&p.first, &[0, 1, 2, 3, 4]),
            "method": "spectral",
            "autofluorescence": true,
        }),
    );
    let quality = &preview["quality"];
    assert_eq!(quality["grade"], "good", "{quality}");
    let stains = quality["stains"].as_array().unwrap();
    assert_eq!(stains.len(), 1, "one row for the five wells: {quality}");
    let green = &stains[0];
    assert_eq!(green["stain"], "Green");
    assert_eq!(green["detector"], "B1-A");
    assert_eq!(green["controls"], 5);
    assert_eq!(green["used"], json!([p.first[0], p.first[1], p.first[2]]));
    assert!(green["agreement"].as_f64().unwrap() > 0.99);
    assert!(green["stain_index"].as_f64().unwrap() >= 20.0);
    // The unstained controls land at zero in the stain, well inside their
    // own spread, and the row is not much widened by the glow's rows.
    let (median, spread) = (
        green["background_median"].as_f64().unwrap(),
        green["background_spread"].as_f64().unwrap(),
    );
    assert!(median.abs() < spread, "{green}");
    assert!(green["spread_factor"].as_f64().unwrap() < 2.0, "{green}");
    assert!(quality["unstained_events"].as_u64().unwrap() > 4_000);

    let rows = preview["controls"].as_array().unwrap();
    assert_eq!(rows[0]["grade"], "good");
    assert_eq!(rows[0]["used"], true);
    // The dim well is graded down and left out.
    assert_ne!(rows[3]["grade"], "good", "{}", rows[3]);
    assert_eq!(rows[3]["used"], false);
    // The well that shines with something else is bright, and still left
    // out, because its light has another shape.
    assert_eq!(rows[4]["used"], false);
    assert!(rows[4]["agreement"].as_f64().unwrap() < 0.5);
    assert!(
        texts(&rows[4]["notices"])
            .iter()
            .any(|n| n.contains("differs from the other controls")),
        "{}",
        rows[4]
    );
    let notes = texts(&preview["notes"]);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("Green: 3 of 5 controls went into the signature; 2 were left out")),
        "{notes:?}"
    );

    // The pooled row is the stain's own signature.
    let matrix = &preview["matrix"];
    let detectors = matrix["detectors"].as_array().unwrap().len();
    assert_eq!(detectors, DETECTORS);
    let row: Vec<f64> = matrix["values"].as_array().unwrap()[..DETECTORS]
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    for (found, expected) in row.iter().zip(GREEN) {
        assert!((found - expected).abs() < 0.02, "{row:?}");
    }
}

#[test]
fn controls_are_found_in_the_cells_when_the_names_say_nothing() {
    // A second workspace with one plate: rows A and C unstained, B and D
    // with the stain, and nothing about it in the names.
    let p = plates("cells");
    let mut paths = Vec::new();
    for at in 0..WELLS {
        let well = format!("{}{}", char::from(b'A' + (at / 6) as u8), at % 6 + 1);
        let path = p.dir.join(format!("Next {well}.fcs"));
        let dye: Option<(&[f64; DETECTORS], f64)> = (at / 6 % 2 == 1).then_some((&GREEN, 15_000.0));
        write_fcs(&path, "Next", &well, &cells(500 + at as u64, dye));
        paths.push(path);
    }
    let added = p.tool("add_samples", json!({ "paths": paths }))["added"].clone();
    let ids: Vec<u64> = added
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_u64().unwrap())
        .collect();
    let steps = p.steps();

    let names = p.tool("propose_controls", json!({ "plate": "Next" }));
    assert_eq!(names["source"], "none");
    assert!(texts(&names["notes"])[0].contains("let FlowGo look for them in the cells"));

    let found = p.tool(
        "propose_controls",
        json!({ "plate": "Next", "look_at_cells": true }),
    );
    assert_eq!(found["source"], "cells", "{found}");
    let mut controls = Vec::new();
    for row in found["controls"]["rows"].as_array().unwrap() {
        let at = ids.iter().position(|id| row[0] == *id).unwrap();
        if row[3] == "unstained" {
            assert_eq!(at / 6 % 2, 0, "{row}");
            assert_eq!(row[4], Value::Null);
            controls.push(json!({ "sample": row[0], "use": "unstained" }));
        } else {
            assert_eq!(at / 6 % 2, 1, "{row}");
            // Named after its detector, since the cells cannot say more.
            assert_eq!(row[4], "B1");
            assert!(row[6].as_str().unwrap().contains("brightest in B1-A"), "{row}");
            controls.push(json!({ "sample": row[0], "use": "stain", "stain": row[4] }));
        }
    }
    let stained = controls.iter().filter(|c| c["use"] == "stain").count();
    assert_eq!(stained, 12);
    assert!(controls.len() - stained >= 6, "{found}");
    let notes = texts(&found["notes"]);
    assert!(
        notes.iter().any(|n| n.contains("cannot be seen this way")),
        "{notes:?}"
    );

    // It is for the person to confirm: unmixing without controls does not
    // take it by itself, and looking stored nothing.
    let refused = p.refused("unmix_plate", json!({ "plate": "Next" }));
    assert!(refused.contains("found no controls"), "{refused}");
    assert_eq!(p.steps(), steps);
    let built = p.tool("unmix_plate", json!({ "plate": "Next", "controls": controls }));
    assert_eq!(built["assigned"], 24);
    let graded = built["built"]["controls"].as_array().unwrap();
    assert!(
        graded
            .iter()
            .all(|row| row["outcome"] == "unstained" || row["grade"] == "good"),
        "{built}"
    );

    // The unstained row alone shows no difference, unless the others are
    // looked at too.
    let row = json!({ "samples": ids[..6], "look_at_cells": true });
    let alone = p.tool("propose_controls", row);
    assert_eq!(alone["source"], "none");
    assert!(
        texts(&alone["notes"])[0].starts_with("Unsure: no color"),
        "{alone}"
    );
    let wide = p.tool(
        "propose_controls",
        json!({ "samples": ids[..6], "look_at_cells": true, "look_everywhere": true }),
    );
    assert_eq!(wide["source"], "cells", "{wide}");
}

/// A plate map for the first plate: A01 to A04 carry the stain, one of them
/// under a name FlowGo cannot read, A05 two stains, A06 is unstained; and
/// for the second one unstained well and one with the dye.
fn map_text(plates: &Plates) -> String {
    let name = |id: u64| -> String {
        plates.tool("list_samples", json!({}))["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[0] == id)
            .map(|row| row[1].as_str().unwrap().to_owned())
            .unwrap()
    };
    let first = [
        "CD3-FITC",
        "Mystery",
        "IgG FITC",
        "Isotype-FITC",
        "CD3 FITC + CD4 PE",
        "Unstained",
    ];
    let second = [(5, "Unstained"), (0, "PE only"), (6, "Mystery"), (7, "CD3-FITC")];
    let mut text = String::from("File name\tStain\tCell line\n");
    for (at, stain) in first.iter().enumerate() {
        text.push_str(&format!("{}\t{stain}\tLine\n", name(plates.first[at])));
    }
    for (at, stain) in second {
        text.push_str(&format!("{}\t{stain}\tLine\n", name(plates.second[at])));
    }
    text
}

#[test]
fn the_plate_map_names_the_controls_and_what_it_leaves_open_is_asked() {
    let p = plates("map");
    // Without a column for the stain the map is no help, and that is said.
    p.tool(
        "apply_plate_map",
        json!({ "text": "Well\tDose\nA01\t10\n", "plate": "Plate_001" }),
    );
    let refused = p.call("comp.propose", json!({ "samples": p.first, "by": "plate_map" }));
    assert_eq!(refused["source"], "none");
    assert!(
        texts(&refused["notes"])[0].contains("only Dose. Name that column Stain"),
        "{refused}"
    );

    p.tool("apply_plate_map", json!({ "text": map_text(&p) }));
    let steps = p.steps();
    let pick = json!({ "plate": "Plate_001" });
    let found = p.tool("propose_controls", pick.clone());
    assert_eq!(found["source"], "plate_map", "{found}");
    let groups = found["controls"].as_array().unwrap();
    let ids = |at: &[usize]| at.iter().map(|at| p.first[*at]).collect::<Vec<u64>>();
    let group =
        |groups: &[Value], stain: Value| groups.iter().find(|one| one["stain"] == stain).cloned().unwrap();
    // The unstained wells of the other plate count, because this one has few.
    let plain = group(groups, Value::Null);
    assert_eq!(plain["samples"], json!([p.first[5], p.second[5]]));
    assert_eq!(
        (&plain["wells"], &plain["on_other_plates"]),
        (&json!("A06"), &json!(1))
    );
    // One dye makes one stain, whatever the antibody. The other plate's well
    // is not needed.
    let green = group(groups, json!("FITC"));
    assert_eq!(green["samples"], json!(ids(&[0, 2, 3])));
    assert_eq!(green["map_says"]["CD3-FITC"], 1);
    // A dye of the mixed well that no well here holds alone.
    let pe = group(groups, json!("PE"));
    assert_eq!(pe["samples"], json!([p.second[0]]));
    assert_eq!(groups.len(), 3);
    assert_eq!(
        found["ask"],
        json!([{ "text": "Mystery", "samples": 1, "wells": ["A02"] }])
    );
    assert!(found["next"].as_str().unwrap().starts_with("Ask the person"));
    assert_eq!(p.steps(), steps);

    // The names can be asked for all the same.
    let mut names = pick.clone();
    names["from_names"] = json!(true);
    assert_eq!(p.tool("propose_controls", names)["source"], "names");

    // The answer counts for every well with the text.
    let mut told = pick.clone();
    told["stains"] = json!({ "mystery": "FITC" });
    let again = p.tool("propose_controls", told.clone());
    assert_eq!(again["ask"], Value::Null, "{again}");
    let green = group(again["controls"].as_array().unwrap(), json!("FITC"));
    assert_eq!(green["samples"], json!(ids(&[0, 1, 2, 3])));

    // And one confirmation unmixes, without the wells that were rejected.
    told["from_plate_map"] = json!(true);
    told["leave_out"] = json!([p.first[3], p.second[0]]);
    let built = p.tool("unmix_plate", told);
    assert_eq!(built["controls_proposed"], 5, "{built}");
    assert_eq!(built["assigned"], 24);
    let stains = built["built"]["controls"].as_array().unwrap();
    assert!(
        stains
            .iter()
            .all(|row| row["sample"] != p.first[3] && row["sample"] != p.second[0])
    );
    assert_eq!(p.steps(), steps + 1);
}

#[test]
fn a_weak_control_is_said_plainly() {
    let p = plates("weak");
    let preview = p.call(
        "comp.run",
        json!({ "controls": p.controls(&p.first, &[3]), "method": "spectral", "autofluorescence": true }),
    );
    let grade = preview["quality"]["grade"].as_str().unwrap();
    assert!(grade == "weak" || grade == "poor", "{}", preview["quality"]);
    let notes = texts(&preview["notes"]);
    assert!(
        notes[0].starts_with(&format!("The control for Green is {grade}: low stain index")),
        "{notes:?}"
    );
    // The matrix is still built: the person decides.
    assert!(preview["matrix"].is_object());

    // Two controls that do not agree: the better one is used, with a doubt.
    let apart = p.call(
        "comp.run",
        json!({ "controls": p.controls(&p.first, &[0, 4]), "method": "spectral", "autofluorescence": true }),
    );
    assert_eq!(apart["quality"]["grade"], "weak", "{}", apart["quality"]);
    assert!(
        texts(&apart["notes"])[0].contains("the controls of this stain do not agree with each other"),
        "{}",
        apart["notes"]
    );
}

#[test]
fn a_plate_is_unmixed_in_one_step_and_its_map_serves_the_next_plate() {
    let p = plates("step");
    // From the names FlowGo can only tell the unstained wells.
    let proposal = p.tool("propose_controls", json!({ "plate": "Plate_001" }));
    assert_eq!(proposal["source"], "names");
    assert_eq!(proposal["controls"]["count"], 2);
    assert_eq!(proposal["controls"]["rows"][0][1], "A06");
    assert_eq!(proposal["controls"]["rows"][0][3], "unstained");
    assert!(texts(&proposal["notes"])[0].starts_with("No sample's name holds a stain"));
    assert_eq!(proposal["control_maps"], json!([]));
    // So unmixing on the proposal alone builds nothing, and stores nothing.
    let before = p.steps();
    let refused = p.refused("unmix_plate", json!({ "plate": "Plate_001" }));
    assert!(refused.contains("No matrix could be built"), "{refused}");
    assert!(
        p.refused("unmix_plate", json!({}))
            .contains("Say which samples to unmix")
    );
    assert_eq!(p.steps(), before);

    // The person picks the wells once.
    let done = p.tool(
        "unmix_plate",
        json!({
            "plate": "Plate_001",
            "controls": p.controls(&p.first, &[0, 1, 2, 3, 4]),
            "name": "Plate 1",
            "save_map": "One colour",
        }),
    );
    assert_eq!(done["done"], true, "{done}");
    assert_eq!(done["assigned"], WELLS);
    assert_eq!(done["saved_map"], "One colour");
    assert_eq!(done["controls_picked"], 7);
    assert_eq!(done["built"]["quality"]["grade"], "good");
    assert_eq!(
        done["built"]["quality"]["stains_graded"][0]["used"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(p.steps(), before + 1, "one step of undo");

    // The quality figures are kept with the matrix.
    let id = done["matrix"].as_u64().unwrap();
    let stored = p.call("comp.get", json!({ "id": id }));
    assert_eq!(stored["setup"]["quality"]["grade"], "good", "{}", stored["setup"]);
    assert_eq!(stored["setup"]["quality"]["stains"][0]["stain"], "Green");
    assert_eq!(stored["setup"]["controls"].as_array().unwrap().len(), 7);

    // The next plate: the map finds the same wells, and one call does it.
    let proposal = p.tool(
        "propose_controls",
        json!({ "plate": "Plate_002", "map": "one colour" }),
    );
    assert_eq!(proposal["source"], "map");
    assert_eq!(proposal["controls"]["count"], 7);
    assert_eq!(proposal["control_maps"], json!(["One colour"]));
    let wells: Vec<&str> = proposal["controls"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[1].as_str().unwrap())
        .collect();
    assert_eq!(wells, ["A01", "A02", "A03", "A04", "A05", "A06", "B01"]);
    let next = p.tool(
        "unmix_plate",
        json!({ "plate": "Plate_002", "map": "One colour", "name": "Plate 2" }),
    );
    assert_eq!(next["assigned"], WELLS, "{next}");
    assert_eq!(next["controls_proposed"], 7);
    assert_eq!(next["built"]["quality"]["grade"], "good");
    assert_eq!(
        p.tool("list_compensation", json!({})).as_array().unwrap().len(),
        2
    );

    // A plate that lacks a well of the map says so.
    let part = p.tool(
        "propose_controls",
        json!({ "samples": p.second[1..].to_vec(), "map": "One colour" }),
    );
    assert_eq!(part["controls"]["count"], 6);
    assert!(texts(&part["notes"])[0].contains("names a well that these samples do not have: A01"));

    // One undo takes the second plate's matrix away again.
    p.tool("undo", json!({}));
    assert_eq!(
        p.tool("list_compensation", json!({})).as_array().unwrap().len(),
        1
    );

    // Maps are kept beside the settings, and can be removed.
    assert_eq!(
        p.call("comp.maps", json!({}))[0]["entries"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    assert_eq!(
        p.call("comp.map_remove", json!({ "name": "one colour" })),
        json!([])
    );
    assert!(
        p.refused(
            "unmix_plate",
            json!({ "plate": "Plate_002", "map": "One colour" })
        )
        .contains("no control map named")
    );
}

/// A dye every cell takes up a little of, where the cells glow themselves.
const DIM_DYE: [f64; DETECTORS] = [0.25, 0.7, 1.0, 0.45, 0.35, 0.05];

/// The workspace of [`plates`] with a third plate of six wells, in which
/// every cell carries some of a dim dye, or nothing when not `dyed`.
fn dim_dye(name: &str, dyed: bool) -> (Plates, Vec<u64>) {
    third_plate(name, dyed.then_some(&DIM_DYE))
}

/// The same with any dye.
fn third_plate(name: &str, dye: Option<&[f64; DETECTORS]>) -> (Plates, Vec<u64>) {
    third_plate_with(name, |at, columns| {
        let Some(dye) = dye else { return };
        let mut rng = Rng(900 + at);
        let amounts: Vec<f64> = (0..EVENTS).map(|_| 120.0 * (0.9 * rng.normal()).exp()).collect();
        for (column, dye) in columns[3..].iter_mut().zip(dye) {
            for (value, amount) in column.iter_mut().zip(&amounts) {
                *value += (amount * dye) as f32;
            }
        }
    })
}

/// The first plates and a third, of six wells of cells without a stain that
/// `change` alters, given the well's position and its columns.
fn third_plate_with(name: &str, change: impl Fn(u64, &mut [Vec<f32>])) -> (Plates, Vec<u64>) {
    let plates = plates(name);
    let folder = plates.dir.join("dye");
    fs::create_dir_all(&folder).unwrap();
    let mut paths = Vec::new();
    for at in 0..6u64 {
        let mut columns = cells(500 + at, None);
        change(at, &mut columns);
        let path = folder.join(format!("Dye_{at}.fcs"));
        write_fcs(&path, "Plate_003", &format!("A{:02}", at + 1), &columns);
        paths.push(path);
    }
    plates.tool("add_samples", json!({ "paths": paths }));
    let ids = plates.tool("list_samples", json!({ "plate": "Plate_003" }))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].as_u64().unwrap())
        .collect();
    (plates, ids)
}

fn with_dye(plates: &Plates, dye: &[u64]) -> Value {
    let mut controls = plates.controls(&plates.first, &[0, 1, 2]);
    for sample in dye {
        controls
            .as_array_mut()
            .unwrap()
            .push(json!({ "sample": sample, "use": "stain", "stain": "Viability" }));
    }
    controls
}

#[test]
fn a_dim_dye_every_cell_carries_gets_a_row_of_its_own() {
    let (plates, dye) = dim_dye("dim-dye", true);
    let run = |controls: Value, autofluorescence: bool| {
        plates.call(
            "comp.run",
            json!({ "controls": controls, "method": "spectral", "autofluorescence": autofluorescence }),
        )
    };
    let found = run(with_dye(&plates, &dye), true);
    let stains = found["quality"]["stains"].as_array().unwrap();
    let row = stains
        .iter()
        .find(|row| row["stain"] == "Viability")
        .unwrap_or_else(|| panic!("{found}"));
    assert_eq!(row["grade"], "weak", "{row}");
    assert!(row["used"].as_array().unwrap().len() >= 4, "{row}");
    assert!(row["agreement"].as_f64().unwrap() >= 0.97, "{row}");
    assert!(
        texts(&found["notes"])
            .iter()
            .any(|note| note.contains("by its color")),
        "{found}"
    );
    // The row has the dye's own shape.
    let outputs = found["matrix"]["outputs"].as_array().unwrap();
    let at = outputs.iter().position(|o| o["label"] == "Viability").unwrap();
    let shape: Vec<f64> = found["matrix"]["values"].as_array().unwrap()[at * DETECTORS..(at + 1) * DETECTORS]
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let alike = dot(&shape, &DIM_DYE) / (dot(&shape, &shape) * dot(&DIM_DYE, &DIM_DYE)).sqrt();
    assert!(alike > 0.97, "{alike}: {shape:?}");

    // Without autofluorescence there is nothing to tell the dye from, and
    // the reply says what to do.
    let without = run(with_dye(&plates, &dye), false);
    assert!(
        texts(&without["notes"])
            .iter()
            .any(|note| note.contains("Viability has no signature")),
        "{without}"
    );
}

#[test]
fn unstained_wells_called_a_dye_get_no_row_by_color() {
    let (plates, wells) = dim_dye("no-dye", false);
    let found = plates.call(
        "comp.run",
        json!({ "controls": with_dye(&plates, &wells), "method": "spectral", "autofluorescence": true }),
    );
    let stains = found["quality"]["stains"].as_array().unwrap();
    assert!(stains.iter().all(|row| row["stain"] != "Viability"), "{found}");
    assert!(
        texts(&found["notes"])
            .iter()
            .any(|note| note.starts_with("Viability could not be found by its color either")),
        "{found}"
    );
}

/// A plate of wells that all carry the dim dye of [`dim_dye`]: six with the
/// dye alone, then eight said to carry the stain of the plate, of which only
/// the first two do so brightly. `dead` is the share of dead cells, which
/// take up much of the dye, in the wells with the dye alone and in the
/// others, and `bright` the amount of the stain in the two bright wells.
fn dyed_stain(name: &str, dead: (f64, f64), bright: f64) -> (Plates, Vec<u64>, Vec<u64>) {
    let plates = plates(name);
    let folder = plates.dir.join("dyed");
    fs::create_dir_all(&folder).unwrap();
    let mut paths = Vec::new();
    for at in 0..14u64 {
        let stain = match at {
            6 | 7 => Some((&GREEN, bright)),
            _ => None,
        };
        let dead = if at < 6 { dead.0 } else { dead.1 };
        let mut columns = cells(700 + at, stain);
        let mut rng = Rng(1_100 + at);
        let amounts: Vec<f64> = (0..EVENTS)
            .map(|_| {
                let amount = 120.0 * (0.9 * rng.normal()).exp();
                if rng.unit() < dead { 40.0 * amount } else { amount }
            })
            .collect();
        for (column, dye) in columns[3..].iter_mut().zip(DIM_DYE) {
            for (value, amount) in column.iter_mut().zip(&amounts) {
                *value += (amount * dye) as f32;
            }
        }
        let path = folder.join(format!("Dyed_{at:02}.fcs"));
        write_fcs(&path, "Plate_004", &format!("A{:02}", at + 1), &columns);
        paths.push(path);
    }
    plates.tool("add_samples", json!({ "paths": paths }));
    let ids: Vec<u64> = plates.tool("list_samples", json!({ "plate": "Plate_004" }))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].as_u64().unwrap())
        .collect();
    assert_eq!(ids.len(), 14);
    let stained = ids[6..].to_vec();
    (plates, ids[..6].to_vec(), stained)
}

/// The stain's row comes from the wells that show it, although most wells
/// given for it show only the dye that all of them carry.
fn stain_is_told_from_the_dye(name: &str, dead: (f64, f64), by_color: bool) {
    let (plates, dye, stained) = dyed_stain(name, dead, 15_000.0);
    let mut controls = plates.controls(&plates.first, &[]);
    let list = controls.as_array_mut().unwrap();
    for sample in &dye {
        list.push(json!({ "sample": sample, "use": "stain", "stain": "Viability" }));
    }
    for sample in &stained {
        list.push(json!({ "sample": sample, "use": "stain", "stain": "Green" }));
    }
    let found = plates.call(
        "comp.run",
        json!({ "controls": controls, "method": "spectral", "autofluorescence": true }),
    );
    let stains = found["quality"]["stains"].as_array().unwrap();
    let row = |stain: &str| {
        stains
            .iter()
            .find(|row| row["stain"] == stain)
            .unwrap_or_else(|| panic!("no row for {stain}: {found}"))
    };
    let green = row("Green");
    assert_eq!(green["grade"], "good", "{green}");
    assert_eq!(green["detector"], "B1-A", "{green}");
    assert_eq!(green["used"], json!([stained[0], stained[1]]), "{green}");
    assert_eq!(green["shows_only"][0]["stain"], "Viability", "{green}");
    assert!(
        green["shows_only"][0]["controls"].as_u64().unwrap() >= 4,
        "{green}"
    );
    assert!(green["similarity"].as_f64().unwrap() < 0.9, "{green}");
    let viability = row("Viability");
    assert_eq!(
        viability["reasons"].to_string().contains("found by its color"),
        by_color,
        "{viability}"
    );
    assert!(
        texts(&found["notes"])
            .iter()
            .any(|note| note.starts_with("Green: 2 of ") && note.contains("only the light of Viability")),
        "{found}"
    );
    // The row has the stain's own shape.
    let outputs = found["matrix"]["outputs"].as_array().unwrap();
    let at = outputs.iter().position(|o| o["label"] == "Green").unwrap();
    let shape: Vec<f64> = found["matrix"]["values"].as_array().unwrap()[at * DETECTORS..(at + 1) * DETECTORS]
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let alike = dot(&shape, &GREEN) / (dot(&shape, &shape) * dot(&GREEN, &GREEN)).sqrt();
    assert!(alike > 0.99, "{alike}: {shape:?}");
}

#[test]
fn a_stain_is_told_from_a_dye_its_wells_carry_when_the_dye_has_a_row() {
    // Dead cells in every well: the dye stands out the ordinary way.
    stain_is_told_from_the_dye("dyed-bright", (0.06, 0.06), false);
}

#[test]
fn a_stain_is_told_from_a_dye_its_wells_carry_when_the_dye_is_found_by_color() {
    // Dead cells in the stained wells only: the dye alone is too dim.
    stain_is_told_from_the_dye("dyed-dim", (0.0, 0.06), true);
}

/// Runs the controls of [`dyed_stain`]; the answer, and the stain's row.
fn rows_of_dyed_stain(name: &str, dead: (f64, f64)) -> (Value, Vec<f64>) {
    let (plates, dye, stained) = dyed_stain(name, dead, 40_000.0);
    let mut controls = plates.controls(&plates.first, &[]);
    let list = controls.as_array_mut().unwrap();
    for (samples, stain) in [(&dye, "Viability"), (&stained[..2].to_vec(), "Green")] {
        for sample in samples {
            list.push(json!({ "sample": sample, "use": "stain", "stain": stain }));
        }
    }
    let found = plates.call(
        "comp.run",
        json!({ "controls": controls, "method": "spectral", "autofluorescence": true }),
    );
    let outputs = found["matrix"]["outputs"].as_array().unwrap();
    let at = outputs.iter().position(|o| o["label"] == "Green").unwrap();
    let row = found["matrix"]["values"].as_array().unwrap()[at * DETECTORS..(at + 1) * DETECTORS]
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    (found, row)
}

fn says_light_was_taken_out(found: &Value) -> bool {
    texts(&found["notes"])
        .iter()
        .any(|note| note.starts_with("The controls of Green also carry Viability"))
}

/// Where most cells of the stained wells are dead, the light of the dye they
/// took up does not stay in the stain's row.
#[test]
fn the_dye_of_dead_cells_is_taken_out_of_a_stains_row() {
    let (found, row) = rows_of_dyed_stain("dyed-dead", (0.3, 0.8));
    assert!(says_light_was_taken_out(&found), "{row:?} {}", found["notes"]);
    // B3, where the dye shines most: the dye of the dead cells would leave
    // 0.2 there.
    assert!((row[2] - GREEN[2]).abs() < 0.05, "{row:?}");
    assert!((row[3] - GREEN[3]).abs() < 0.05, "{row:?}");
    // And the stain's own light stays.
    assert!((row[1] - GREEN[1]).abs() < 0.05, "{row:?}");
}

/// Where few are, the row is right as it is and is not touched.
#[test]
fn a_stains_row_without_a_dyes_light_is_left_alone() {
    let (found, row) = rows_of_dyed_stain("dyed-live", (0.3, 0.02));
    assert!(!says_light_was_taken_out(&found), "{found}");
    assert!((row[2] - GREEN[2]).abs() < 0.05, "{row:?}");
}

/// A dye that shines where the cells hardly glow.
const FAR_DYE: [f64; DETECTORS] = [0.05, 0.1, 0.15, 0.3, 1.0, 0.7];

/// Unmixes the third plate of [`third_plate`] with these controls.
fn unmix_third(plates: &Plates, samples: &[u64], controls: Value) -> Value {
    plates.call(
        "comp.unmix",
        json!({ "samples": samples, "controls": controls, "method": "spectral" }),
    )
}

/// Controls of FITC and PE among the wells of the first plate, with its two
/// unstained ones. "PE" in a well of the green stain is the wrong color;
/// A05 shines where PE does.
fn green_and_pe(p: &Plates, fitc: &[usize], pe: &[usize]) -> Value {
    let mut controls = p.controls(&p.first, &[]);
    for (stain, wells) in [("FITC", fitc), ("CD4 PE", pe)] {
        for at in wells {
            controls
                .as_array_mut()
                .unwrap()
                .push(json!({ "sample": p.first[*at], "use": "stain", "stain": stain }));
        }
    }
    controls
}

#[test]
fn a_stain_with_the_wrong_color_gets_no_row() {
    let p = plates("wrong-color");
    let reply = unmix_third(&p, &p.first, green_and_pe(&p, &[0, 1, 2], &[7, 8]));
    let preview = &reply["preview"];
    let labels: Vec<&str> = preview["matrix"]["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|output| output["label"].as_str())
        .collect();
    assert!(labels.contains(&"FITC"), "{labels:?}");
    assert!(!labels.contains(&"CD4 PE"), "{labels:?}");
    assert_eq!(
        preview["wrong_color"],
        json!([{
            "stain": "CD4 PE",
            "dye": "PE",
            "detector": "B1-A",
            "expected": "B5-A",
            "controls": [p.first[7], p.first[8]],
            "brighter": [p.first[4]],
        }])
    );
    // Said before anything else, with the well that would do.
    let notes = texts(&preview["notes"]);
    assert!(
        notes[0].starts_with("CD4 PE has no result: its controls have the wrong color.")
            && notes[0].contains("while PE shines in B5-A")
            && notes[0].contains("Plate_001_A05"),
        "{notes:?}"
    );
    let control = |sample: u64| {
        let rows = preview["controls"].as_array().unwrap();
        rows.iter().find(|row| row["sample"] == sample).unwrap()
    };
    assert_eq!(control(p.first[7])["used"], false);
    assert!(
        texts(&control(p.first[7])["notices"])
            .iter()
            .any(|note| note.contains("wrong color")),
        "{}",
        control(p.first[7])
    );
    // It is kept with the matrix, and the check of the plate tells.
    let stored = p.call("comp.get", json!({ "id": reply["report"]["matrix"] }));
    assert_eq!(stored["setup"]["quality"]["wrong_color"], preview["wrong_color"]);
    let check = p.tool("check_plate", json!({ "plate": "Plate_001" }));
    assert_eq!(
        check["matrices"][0]["refused_for_wrong_color"][0]["stain"], "CD4 PE",
        "{}",
        check["matrices"]
    );

    // With the well it names, the stain has its row, and the wells of the
    // wrong color do not spoil it.
    let better = unmix_third(&p, &p.first, green_and_pe(&p, &[0, 1, 2], &[7, 8, 4]));
    let preview = &better["preview"];
    assert!(preview.get("wrong_color").is_none(), "{}", preview["wrong_color"]);
    let stains = preview["quality"]["stains"].as_array().unwrap();
    let pe = stains.iter().find(|row| row["stain"] == "CD4 PE").unwrap();
    assert_eq!(pe["detector"], "B5-A", "{pe}");
    assert_eq!(pe["used"], json!([p.first[4]]), "{pe}");
}

#[test]
fn nothing_is_unmixed_when_the_only_stain_has_the_wrong_color() {
    let p = plates("only-wrong-color");
    let steps = p.steps();
    let refused = p.refused(
        "unmix_plate",
        json!({ "plate": "Plate_001", "controls": green_and_pe(&p, &[], &[0, 1, 2]) }),
    );
    assert!(
        refused.contains("CD4 PE has no result: its controls have the wrong color.")
            && refused.contains("Plate_001_A05"),
        "{refused}"
    );
    assert_eq!(p.steps(), steps);

    // The same without autofluorescence, where the stain is told by its
    // detector only. And a name that speaks of no dye is not judged.
    let run = |controls: Value| {
        p.call(
            "comp.run",
            json!({ "controls": controls, "method": "spectral", "autofluorescence": false }),
        )
    };
    let bare = run(green_and_pe(&p, &[], &[0, 1, 2]));
    assert!(bare["matrix"].is_null(), "{}", bare["matrix"]);
    assert_eq!(bare["wrong_color"][0]["detector"], "B1-A");
    assert!(run(p.controls(&p.first, &[0, 1, 2]))["matrix"].is_object());
}

#[test]
fn a_dye_without_a_control_is_reported() {
    let (plates, dyed) = third_plate("no-control", Some(&FAR_DYE));
    let reply = unmix_third(&plates, &dyed, plates.controls(&plates.first, &[0, 1, 2]));
    let quality = &reply["preview"]["quality"];
    assert_eq!(quality["samples_checked"], 6, "{quality}");
    let found = &quality["unexplained"];
    assert!(found["samples"].as_array().unwrap().len() >= 5, "{quality}");
    assert_eq!(found["detectors"][0], "B5-A", "{found}");
    assert!(found["share"].as_f64().unwrap() > 0.05, "{found}");
    // Said before anything else, with the detector it is left in.
    let notes = texts(&reply["preview"]["notes"]);
    assert!(
        notes[0].contains("carry light that no row of the matrix explains")
            && notes[0].contains(found["detectors"][0].as_str().unwrap()),
        "{notes:?}"
    );
    // It is kept with the matrix.
    let stored = plates.call("comp.get", json!({ "id": reply["report"]["matrix"] }));
    assert_eq!(&stored["setup"]["quality"]["unexplained"], found);

    // Named as a control, the dye has a row and nothing is left over.
    let named = unmix_third(&plates, &dyed, with_dye(&plates, &dyed));
    let quality = &named["preview"]["quality"];
    assert_eq!(quality["samples_checked"], 6, "{quality}");
    assert!(quality.get("unexplained").is_none(), "{quality}");
}

#[test]
fn cells_that_read_below_zero_are_reported_sample_by_sample() {
    // In two of the six wells, some of the cells lost light where the stain
    // shines the most: every third in one, every fifth in the other.
    let (plates, wells) = third_plate_with("below-zero", |at, columns| {
        let every = match at {
            1 => 5,
            4 => 3,
            _ => return,
        };
        columns[3]
            .iter_mut()
            .step_by(every)
            .for_each(|value| *value -= 400.0);
    });
    let reply = unmix_third(&plates, &wells, plates.controls(&plates.first, &[0, 1, 2]));
    let quality = &reply["preview"]["quality"];
    let low = &quality["reads_low"];
    let samples = low["samples"].as_array().unwrap();
    assert_eq!(
        samples
            .iter()
            .map(|low| low["sample"].as_u64().unwrap())
            .collect::<Vec<u64>>(),
        [wells[4], wells[1]],
        "{quality}"
    );
    for (low, share) in samples.iter().zip([1.0 / 3.0, 0.2]) {
        assert!((low["share"].as_f64().unwrap() - share).abs() < 0.04, "{low}");
        assert_eq!(low["detector"], "B1-A");
    }
    assert_eq!(low["looked_at"], 6);
    assert_eq!(low["detectors"], json!(["B1-A"]));
    assert_eq!(low["stains"], json!(["Green"]));
    // Two wells are too few to speak of a dye.
    assert!(quality.get("unexplained").is_none(), "{quality}");
    let notes = texts(&reply["preview"]["notes"]);
    assert!(
        notes[0].starts_with("In 2 of 6 samples, part of the cells read below zero in B1-A")
            && notes[0].contains("Green comes out too low"),
        "{notes:?}"
    );

    // It is kept with the matrix, and the check of the plate names the
    // wells it was asked about.
    let stored = plates.call("comp.get", json!({ "id": reply["report"]["matrix"] }));
    assert_eq!(&stored["setup"]["quality"]["reads_low"], low);
    let checked = plates.tool("check_plate", json!({ "samples": [wells[0], wells[1]] }));
    let found = &checked["matrices"][0]["detectors_below_zero"];
    assert_eq!(found["count"], 1, "{checked}");
    let checked = plates.tool("check_plate", json!({ "samples": [wells[0]] }));
    assert!(
        checked["matrices"][0]["detectors_below_zero"].is_null(),
        "{checked}"
    );
}

#[test]
fn a_plate_whose_light_is_explained_gets_no_warning() {
    let (plates, plain) = dim_dye("explained", false);
    // Cells without a stain, on a plate the controls are not on.
    let reply = unmix_third(&plates, &plain, plates.controls(&plates.first, &[0, 1, 2]));
    let quality = &reply["preview"]["quality"];
    assert_eq!(quality["samples_checked"], 6, "{quality}");
    assert!(quality.get("unexplained").is_none(), "{quality}");
    assert!(quality.get("reads_low").is_none(), "{quality}");
    // The controls' own plate. One well shines with something else, which
    // is not enough to speak of the plate, and the two unstained controls
    // are not judged by themselves.
    let reply = unmix_third(&plates, &plates.first, plates.controls(&plates.first, &[0, 1, 2]));
    let quality = &reply["preview"]["quality"];
    assert_eq!(quality["samples_checked"], WELLS - 2, "{quality}");
    assert!(quality.get("unexplained").is_none(), "{quality}");

    // Without autofluorescence there is nothing to hold the samples
    // against, and the reply says so.
    let reply = plates.call(
        "comp.unmix",
        json!({
            "samples": plain,
            "controls": plates.controls(&plates.first, &[0, 1, 2]),
            "method": "spectral",
            "autofluorescence": false,
        }),
    );
    assert!(reply["preview"]["quality"].get("samples_checked").is_none());
    assert!(
        texts(&reply["preview"]["notes"])
            .iter()
            .any(|note| note.contains("were not checked for light")),
        "{reply}"
    );
}

#[test]
fn unmixed_dyes_get_one_axis_for_the_plate_that_holds_the_cells_around_zero() {
    let p = plates_at("axis", 8.0);
    let shown = |sample: u64, name: &str| -> (Value, bool) {
        let rows = p.call("scales.list", json!({ "sample": sample }));
        let row = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .clone();
        (row["scale"].clone(), row["stored"].as_bool().unwrap())
    };
    let detector = shown(p.first[0], "B1-A").0;
    let unmix = |controls: Value, method: &str| {
        p.call(
            "comp.unmix",
            json!({ "samples": p.first, "controls": controls, "method": method }),
        );
    };
    // A compensated detector is shown as the detector is, like in FlowJo.
    unmix(p.controls(&p.first, &[0, 1, 2]), "compensation");
    assert_eq!(shown(p.first[0], "Comp-B1-A").0, detector);
    unmix(p.controls(&p.first, &[0, 1, 2]), "spectral");

    // Every sample of the plate has the same axis, and none is stored.
    let (dye, stored) = shown(p.first[0], "Comp-B1-A");
    assert!(!stored);
    for sample in &p.first {
        assert_eq!(shown(*sample, "Comp-B1-A"), (dye.clone(), false));
    }
    // It ends where the detector's own does and gives zero at least as
    // much room.
    assert_eq!(dye["type"], "biex");
    assert_eq!(dye["max_range"], detector["max_range"]);
    let decades = |scale: &Value| scale["pos"].as_f64().unwrap();
    assert!(decades(&dye) < decades(&detector), "{dye} {detector}");
    assert!(decades(&dye) >= decades(&detector) - 1.0, "{dye} {detector}");
    // The detectors keep theirs, and so do the samples without the matrix.
    assert_eq!(shown(p.first[0], "B1-A").0, detector);

    // The first gate stores the axis it is drawn on. Another matrix may
    // change the default of the other samples, and never that one.
    let at = |sample: u64, name: &str| {
        p.call("scales.list", json!({ "sample": sample }))
            .as_array()
            .unwrap()
            .iter()
            .position(|row| row["name"] == name)
            .unwrap()
    };
    p.call(
        "gates.add",
        json!({ "sample": p.first[0], "name": "Bright", "parent": null, "gate": {
            "type": "rectangle", "x": at(p.first[0], "Comp-B1-A"), "y": at(p.first[0], "SSC-A"),
            "x_range": { "min": 2.0e3, "max": 1.0e5 }, "y_range": { "min": 0.0, "max": 2.0e5 } } }),
    );
    assert_eq!(shown(p.first[0], "Comp-B1-A"), (dye.clone(), true));
    assert_eq!(shown(p.first[1], "Comp-B1-A"), (dye.clone(), false));
    unmix(p.controls(&p.first, &[0, 2]), "spectral");
    assert_eq!(shown(p.first[0], "Comp-B1-A"), (dye, true));
}

/// What a workspace says of its unmixed data: for each file its matrix's
/// name, its parameters with their labels and axes, the count of every
/// population, and medians of the unmixed dye.
fn unmixed_facts(p: &Plates) -> Vec<Value> {
    let matrices = p.call("comp.list", json!({}));
    let mut facts = Vec::new();
    for sample in p.call("samples.list", json!({})).as_array().unwrap() {
        let id = sample["id"].as_u64().unwrap();
        let scales = p.call("scales.list", json!({ "sample": id }));
        let axes: Vec<Value> = scales
            .as_array()
            .unwrap()
            .iter()
            .map(|row| json!([row["name"], row["label"], row["scale"]]))
            .collect();
        let tree = p.call("gates.tree", json!({ "sample": id }));
        let mut populations = Vec::new();
        for row in tree["populations"].as_array().unwrap() {
            let dye = scales
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["name"].as_str().unwrap().starts_with("Comp-"));
            let median = dye.map(|dye| {
                p.call(
                    "stats.compute",
                    json!({ "sample": id, "requests": [
                        { "population": row["id"], "stat": "median", "parameter": dye["index"] }] }),
                )["values"][0]
                    .clone()
            });
            populations.push(json!([row["name"], row["count"], median]));
        }
        let matrix: Vec<&Value> = matrices
            .as_array()
            .unwrap()
            .iter()
            .filter(|matrix| matrix["samples"].as_array().unwrap().contains(&json!(id)))
            .map(|matrix| &matrix["name"])
            .collect();
        facts.push(json!({
            "file": sample["name"], "matrix": matrix, "axes": axes, "populations": populations,
            "problem": tree["problem"],
        }));
    }
    facts
}

/// Reads a `.wsp` file of the two plates into a new workspace.
fn read_back(p: &Plates, wsp: &Path, name: &str) -> Plates {
    let dir = p.dir.join(name);
    fs::create_dir_all(&dir).unwrap();
    let mut back = Plates {
        session: Session::new(SessionConfig::under(dir.join("app"))),
        dir,
        first: Vec::new(),
        second: Vec::new(),
    };
    let target = back.dir.join("w.flowgo");
    let report = back.call("flowjo.import", json!({ "path": wsp, "target": target }));
    let mut ids = report["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_u64().unwrap());
    back.first = ids.by_ref().take(WELLS).collect();
    back.second = ids.collect();
    assert_eq!(back.second.len(), WELLS);
    back
}

/// Every shape of gate, on the unmixed dye and the unmixed glow of a sample.
fn gate_unmixed(p: &Plates, sample: u64) {
    let scales = p.call("scales.list", json!({ "sample": sample }));
    let at = |label: &str| {
        let mut rows = scales.as_array().unwrap().iter();
        rows.position(|row| row["label"] == label || row["name"] == label)
            .unwrap_or_else(|| panic!("no {label}"))
    };
    let (dye, glow, side) = (at("Green"), at("AF 1"), at("SSC-A"));
    for (name, gate) in [
        (
            "Rectangle",
            json!({ "type": "rectangle", "x": dye, "y": side,
                    "x_range": { "min": 2.0e3, "max": 1.0e5 }, "y_range": { "min": 1.0e4, "max": 2.0e5 } }),
        ),
        (
            "Polygon",
            json!({ "type": "polygon", "x": dye, "y": glow,
                    "vertices": [[-500.0, -300.0], [900.0, -200.0], [30_000.0, 250.0], [2_000.0, 900.0]] }),
        ),
        (
            "Ellipse",
            json!({ "type": "ellipse", "x": dye, "y": glow,
                    "foci": [[100.0, 100.0], [160.0, 130.0]], "distance": 150.0 }),
        ),
        (
            "Range",
            json!({ "type": "range", "x": dye, "range": { "min": -40.0, "max": 700.0 } }),
        ),
        (
            "Quadrant",
            json!({ "type": "quadrant", "x": dye, "y": glow, "split": [1_000.0, 300.0] }),
        ),
        (
            "Half",
            json!({ "type": "bisector", "x": dye, "y": side, "split": 1_500.0 }),
        ),
    ] {
        p.call(
            "gates.add",
            json!({ "sample": sample, "name": name, "parent": null, "gate": gate }),
        );
    }
}

#[test]
fn unmixed_data_goes_to_flowjo_and_comes_back() {
    // With this much gain the unmixed axis is not the detector's.
    let p = plates_at("flowjo", 8.0);
    let unmix = |p: &Plates, plate: &str, ids: &[u64]| {
        let done = p.tool(
            "unmix_plate",
            json!({ "plate": plate, "controls": p.controls(ids, &[0, 1, 2]), "name": plate,
                    "autofluorescence": true, "method": "spectral" }),
        );
        assert_eq!(done["assigned"], WELLS, "{done}");
    };
    unmix(&p, "Plate_001", &p.first);
    gate_unmixed(&p, p.first[0]);
    p.call(
        "tables.create",
        json!({ "name": "Dye", "columns": [
            { "kind": "statistic", "path": ["Range"], "stat": "median", "parameter": "Comp-B1-A" }] }),
    );
    let before = unmixed_facts(&p);
    assert_eq!(before[0]["populations"].as_array().unwrap().len(), 10);
    for row in before[0]["populations"].as_array().unwrap() {
        assert!(row[1].as_u64().unwrap() > 0, "{row}");
    }

    // Written whole, the file gives back the matrix, what its results
    // measure, the axes and every count and median.
    let whole = p.dir.join("whole.wsp");
    let saved = p.call("flowjo.save", json!({ "path": whole }));
    assert_eq!(saved["based_on"], Value::Null);
    assert_eq!(saved["notes"], json!([]));
    let back = read_back(&p, &whole, "back");
    for (was, is) in before.iter().zip(unmixed_facts(&back)) {
        assert_eq!(*was, is);
    }

    // The matrix carries what readers of the format ask of a spectral one,
    // once in the list and once on every sample, always with one id.
    let text = fs::read_to_string(&whole).unwrap();
    let matrices: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("<transforms:spilloverMatrix"))
        .collect();
    assert_eq!(matrices.len(), 1 + WELLS);
    assert!(matrices.iter().all(|matrix| *matrix == matrices[0]));
    for wanted in [
        "spectral=\"1\"",
        "weightOptAlgorithmType=\"OLS\"",
        "transforms:id=\"",
    ] {
        assert!(matrices[0].contains(wanted), "{}", matrices[0]);
    }
    // The detectors the results are named after come first in every row.
    let columns: Vec<&str> = text
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("<transforms:coefficient data-type:parameter=\"")
        })
        .filter_map(|line| line.split('"').next())
        .take(DETECTORS)
        .collect();
    assert_eq!(columns, ["B1-A", "B3-A", "B2-A", "B4-A", "B5-A", "B6-A"]);
    assert!(text.contains("parameterName=\"Comp-B1-A :: Green\""));

    // A second trip that changed nothing gives the same file.
    let same = p.dir.join("same.wsp");
    let saved = back.call("flowjo.save", json!({ "path": same }));
    assert_eq!(saved["changed"], 0);
    assert_eq!(fs::read(&same).unwrap(), fs::read(&whole).unwrap());

    // The other plate is unmixed after the file came in, so the save starts
    // from that file, and its samples get a matrix they did not have.
    unmix(&back, "Plate_002", &back.second);
    gate_unmixed(&back, back.second[7]);
    let before = unmixed_facts(&back);
    assert_eq!(before[WELLS + 7]["matrix"], json!(["Plate_002"]));
    let edited = p.dir.join("edited.wsp");
    let saved = back.call("flowjo.save", json!({ "path": edited }));
    assert!(saved["based_on"].is_string(), "{saved}");
    assert_eq!(saved["notes"], json!([]));
    let again = read_back(&p, &edited, "again");
    for (was, is) in before.iter().zip(unmixed_facts(&again)) {
        assert_eq!(*was, is);
    }

    // A gate on a parameter the file cannot hold is said, not lost quietly.
    p.call(
        "derived.put",
        json!({ "name": "Ratio", "formula": "[Comp-B1-A] / [SSC-A]", "max": 10 }),
    );
    let scales = p.call("scales.list", json!({ "sample": p.first[0] }));
    let ratio = scales
        .as_array()
        .unwrap()
        .iter()
        .position(|row| row["name"] == "Ratio");
    p.call(
        "gates.add",
        json!({ "sample": p.first[0], "name": "Dense", "parent": null,
                "gate": { "type": "range", "x": ratio, "range": { "min": 0.1 } } }),
    );
    let saved = p.call("flowjo.save", json!({ "path": p.dir.join("ratio.wsp") }));
    let notes = texts(&saved["notes"]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("parameter Ratio") && notes[0].ends_with("Dense."),
        "{}",
        notes[0]
    );
}
