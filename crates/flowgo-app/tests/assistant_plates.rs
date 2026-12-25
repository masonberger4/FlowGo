//! The assistant's tools on a whole made-up plate: 96 wells with controls,
//! from raw files to an exported table, the way an agent works one.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::assistant::{call_tool, mcp};
use flowgo_app::{Session, SessionConfig};
use serde_json::{Value, json};

const NAMES: [&str; 10] = [
    "FSC-A", "FSC-H", "SSC-A", "B1-A", "B2-A", "B3-A", "B4-A", "B5-A", "B6-A", "Time",
];
const DETECTORS: usize = 6;
const EVENTS: usize = 1_500;
/// What the cells look like on their own.
const GLOW: [f64; DETECTORS] = [0.5, 0.6, 1.0, 0.8, 0.3, 0.1];
/// Row `i` is what stain `i` looks like in the six detectors.
const DYES: [[f64; DETECTORS]; 2] = [[1.0, 0.35, 0.1, 0.02, 0.0, 0.0], [0.0, 0.0, 0.02, 0.2, 1.0, 0.45]];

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

/// Cells carrying the stains in `stains`, with some debris.
fn cells(seed: u64, stains: &[usize]) -> Vec<Vec<f32>> {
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
        for stain in stains {
            if !debris && rng.unit() < 0.5 {
                let amount = 15_000.0 * (0.4 * rng.normal()).exp();
                for (at, value) in light.iter_mut().enumerate() {
                    *value += amount * DYES[*stain][at];
                }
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

struct Plate {
    session: Session,
    dir: PathBuf,
}

/// A workspace with a full 96-well plate and two wells of a second one.
/// Wells A01 and A02 of the first carry one stain each, A03 carries none,
/// and the others carry both. The file names are as long as real ones get.
fn plate(name: &str) -> Plate {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-plates-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    let files = dir.join("a folder with a long name so that every path is long");
    fs::create_dir_all(&files).unwrap();
    let mut paths = Vec::new();
    for at in 0..98usize {
        let (plate, at) = if at < 96 {
            ("Plate_001", at)
        } else {
            ("Plate_002", at - 96)
        };
        let well = format!("{}{:02}", char::from(b'A' + (at / 12) as u8), at % 12 + 1);
        let stains: &[usize] = match (plate, at) {
            ("Plate_001", 0) => &[0],
            ("Plate_001", 1) => &[1],
            ("Plate_001", 2) => &[],
            _ => &[0, 1],
        };
        let path = files.join(format!(
            "{plate}_{well}_made up sample with a rather long name for the list.fcs"
        ));
        write_fcs(&path, plate, &well, &cells(paths.len() as u64 + 1, stains));
        paths.push(path);
    }
    let session = Session::new(SessionConfig::under(dir.join("app")));
    let plate = Plate { session, dir };
    flowgo_app::dispatch(
        &plate.session,
        "workspace.create",
        json!({ "path": plate.dir.join("w.flowgo") }),
    )
    .unwrap();
    let report = plate.tool("add_samples", json!({ "paths": paths }));
    assert_eq!(report["added"].as_array().unwrap().len(), 98);
    plate
}

impl Plate {
    /// A tool's reply, which must be whole: JSON that parses.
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

    fn labels(&self) -> Vec<String> {
        self.tool("history", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["undone"] == false)
            .map(|row| row["label"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The positions of parameters by name, for one sample.
    fn at(&self, sample: u64, name: &str) -> usize {
        self.tool("sample_parameters", json!({ "sample": sample }))["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .position(|p| p["name"] == name)
            .unwrap()
    }
}

/// The ids in the first column of a table reply.
fn ids(reply: &Value) -> Vec<u64> {
    reply["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].as_u64().unwrap())
        .collect()
}

#[test]
fn samples_are_listed_short_in_pages_and_by_plate() {
    let p = plate("list");
    // Every page is whole, and following next_offset gives every sample once.
    let mut seen = Vec::new();
    let mut offset = json!(0);
    while !offset.is_null() {
        let page = p.tool("list_samples", json!({ "offset": offset }));
        assert_eq!(page["total"], 98);
        assert_eq!(page["events"], 98 * EVENTS);
        assert_eq!(page["columns"], json!(["id", "name", "well", "plate", "events"]));
        seen.extend(ids(&page));
        offset = page["next_offset"].clone();
    }
    assert_eq!(seen.len(), 98);
    let first = p.tool("list_samples", json!({ "limit": 1 }));
    assert_eq!(first["next_offset"], 1);
    assert_eq!(first["rows"][0][2], "A01");
    assert_eq!(first["rows"][0][4], EVENTS);

    // By plate, by a part of the name, and by group.
    let second = p.tool("list_samples", json!({ "plate": "plate_002" }));
    assert_eq!(second["total"], 2);
    let both = p.tool("list_samples", json!({ "name_contains": "_A01_" }));
    assert_eq!(both["total"], 2);
    let group = p.tool("create_group", json!({ "name": "Two", "samples": ids(&second) }));
    assert_eq!(group["members"], 2);
    let group = group["group"].as_u64().unwrap();
    // A rule that matches nothing says so.
    let none = p.tool(
        "create_group",
        json!({ "name": "None", "criteria": [{ "keyword": "NAME", "test": "starts_with", "value": "x" }] }),
    );
    assert_eq!(none["members"], 0);
    assert!(none["note"].is_string());
    assert_eq!(
        ids(&p.tool("list_samples", json!({ "group": group }))),
        ids(&second)
    );
    assert_eq!(
        p.tool("list_samples", json!({ "group": group, "name_contains": "A02" }))["total"],
        1
    );

    // The path only on request, and nothing that does not exist.
    let wide = p.tool(
        "list_samples",
        json!({ "limit": 2, "fields": ["path", "missing"] }),
    );
    assert_eq!(wide["columns"].as_array().unwrap().len(), 7);
    assert!(wide["rows"][0][5].as_str().unwrap().ends_with(".fcs"));
    assert_eq!(wide["rows"][0][6], false);
    assert!(
        p.refused("list_samples", json!({ "fields": ["colour"] }))
            .contains("colour")
    );
    assert!(
        p.refused("list_samples", json!({ "samples": [9_999] }))
            .contains("9999")
    );
    assert!(
        p.refused("list_samples", json!({ "group": 9_999 }))
            .contains("9999")
    );
}

#[test]
fn a_raw_plate_becomes_a_table_in_one_undoable_job() {
    let p = plate("job");
    let first = ids(&p.tool("list_samples", json!({ "limit": 3 })));
    let before = p.labels();

    let channels = p.tool("compensation_channels", json!({ "plate": "Plate_001" }));
    assert_eq!(channels["detectors"].as_array().unwrap().len(), DETECTORS);

    // The preview stores nothing and says how good the controls are.
    let recipe = json!({
        "controls": [
            { "sample": first[0], "use": "stain", "stain": "Green" },
            { "sample": first[1], "use": "stain", "stain": "Red" },
            { "sample": first[2], "use": "unstained" },
        ],
        "method": "spectral",
        "name": "Plate matrix",
    });
    let preview = p.tool("preview_compensation", recipe.clone());
    assert_eq!(preview["built"], true, "{preview}");
    assert_eq!(preview["quality"]["stains"], 2);
    assert_eq!(preview["quality"]["unstained"], 1);
    assert_eq!(preview["quality"]["failed"], 0);
    assert!(preview["quality"]["lowest_stain_index"].as_f64().unwrap() > 5.0);
    // Autofluorescence is taken out unless the caller says no.
    assert!(preview["quality"]["autofluorescence_explained"].as_f64().unwrap() > 0.5);
    let stains: Vec<&Value> = preview["controls"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["outcome"] == "stain")
        .collect();
    assert_eq!(stains[0]["detector"], "B1-A");
    assert_eq!(stains[1]["detector"], "B5-A");
    assert_eq!(p.tool("list_compensation", json!({})), json!([]));
    assert_eq!(p.labels(), before);

    // Two controls of one stain that do not agree are called out.
    let twice = p.tool(
        "preview_compensation",
        json!({ "controls": [
            { "sample": first[0], "use": "stain", "stain": "Green" },
            { "sample": first[1], "use": "stain", "stain": "green" },
            { "sample": first[2], "use": "unstained" },
        ] }),
    );
    assert!(
        twice["notes"][0]
            .as_str()
            .unwrap()
            .starts_with("The control for Green is weak: the controls of this stain do not agree"),
        "{twice}"
    );
    assert_eq!(preview["notes"], json!([]));

    // The job: a matrix, gates on 96 wells and a table.
    p.tool("begin_job", json!({ "label": "Unmix and gate plate 1" }));
    let mut apply = recipe;
    apply["plate"] = json!("Plate_001");
    let applied = p.tool("apply_compensation", apply);
    assert_eq!(applied["assigned"], 96, "{applied}");
    assert_eq!(applied["left_out"]["count"], 0);
    let (area, height, side) = (
        p.at(first[0], "FSC-A"),
        p.at(first[0], "FSC-H"),
        p.at(first[0], "SSC-A"),
    );
    let gated = p.tool(
        "auto_gate_samples",
        json!({ "like": first[0], "plate": "Plate_001", "steps": [
            { "kind": "cells", "x": area, "y": side },
            { "kind": "single_cells", "x": area, "y": height },
        ] }),
    );
    assert_eq!(gated["gated"], 96, "{gated}");
    assert_eq!(gated["populations_added"], 192);
    let table = p.tool(
        "create_table",
        json!({ "name": "Results", "columns": [
            { "kind": "statistic", "path": ["Cells", "Single Cells"], "stat": "count" },
        ] }),
    );
    let ended = p.tool("end_job", json!({}));
    assert_eq!(ended["ended"], "Unmix and gate plate 1");
    assert_eq!(p.tool("end_job", json!({}))["ended"], Value::Null);
    assert_eq!(p.labels()[0], "Unmix and gate plate 1");
    assert_eq!(p.labels().len(), before.len() + 1);

    // One reply shows the plate's gates, and which samples have none.
    let mut rows = 0;
    let mut offset = json!(0);
    while !offset.is_null() {
        let page = p.tool("plate_gates", json!({ "plate": "Plate_001", "offset": offset }));
        assert_eq!(
            page["columns"],
            json!(["id", "name", "well", "events", "Cells", "Cells/Single Cells"])
        );
        assert_eq!(page["without_gates"], json!([]));
        assert_eq!(page["problems"], json!([]));
        for row in page["rows"].as_array().unwrap() {
            let (events, cells, single) = (
                row[3].as_u64().unwrap(),
                row[4].as_u64().unwrap(),
                row[5].as_u64().unwrap(),
            );
            assert!(events >= cells && cells >= single && single > 1_000, "{row}");
            rows += 1;
        }
        offset = page["next_offset"].clone();
    }
    assert_eq!(rows, 96);
    let second = p.tool("plate_gates", json!({ "plate": "Plate_002", "percent": true }));
    assert_eq!(second["without_gates"].as_array().unwrap().len(), 2);

    let out = p.dir.join("results.csv");
    let id = table["ids"][0].as_u64().unwrap_or_else(|| panic!("{table}"));
    p.tool("export_table", json!({ "id": id, "path": out }));
    assert!(fs::read_to_string(&out).unwrap().lines().count() > 96);

    let counts = p.tool("plate_gates", json!({ "plate": "Plate_001", "limit": 50 }));
    // One undo takes back the matrix, the gates and the table.
    p.tool("undo", json!({}));
    assert_eq!(p.labels(), before);
    assert_eq!(p.tool("list_compensation", json!({})), json!([]));
    assert_eq!(p.tool("list_tables", json!({})), json!([]));
    assert_eq!(
        p.tool("plate_gates", json!({ "plate": "Plate_001", "limit": 50 }))["columns"],
        json!(["id", "name", "well", "events"])
    );
    p.tool("redo", json!({}));
    assert_eq!(
        p.tool("plate_gates", json!({ "plate": "Plate_001", "limit": 50 })),
        counts
    );

    // The matrix can be taken away from a plate and given back.
    let matrix = p.tool("list_compensation", json!({}))[0].clone();
    assert_eq!(matrix["samples"], 96);
    p.tool("assign_compensation", json!({ "plate": "Plate_001" }));
    assert_eq!(p.tool("list_compensation", json!({}))[0]["samples"], 0);
    let given = p.tool(
        "assign_compensation",
        json!({ "matrix": matrix["id"], "samples": first }),
    );
    assert_eq!(given["assigned"], 3);

    // A gate on one of its results is named when the matrix goes again.
    let parameters = p.tool("sample_parameters", json!({ "sample": first[0] }));
    let unmixed = parameters["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|row| row["name"].as_str().filter(|name| name.starts_with("Comp-")))
        .unwrap()
        .to_owned();
    p.tool(
        "add_gate",
        json!({ "sample": first[0], "name": "Bright", "gate": {
            "type": "range", "x": p.at(first[0], &unmixed), "range": { "min": 1_000.0 }
        } }),
    );
    // Each way to take its parameter away is held back, with the gate named,
    // and stores nothing until the person has said yes.
    let labels = p.labels();
    let other = json!([
        { "sample": first[1], "use": "stain", "stain": "Red" },
        { "sample": first[2], "use": "unstained" },
    ]);
    let recipe = json!({
        "controls": other, "method": "compensation", "samples": [first[0]], "name": "Other",
    });
    for (tool, arguments) in [
        ("assign_compensation", json!({ "samples": [first[0]] })),
        ("apply_compensation", recipe.clone()),
        ("unmix_plate", recipe),
    ] {
        let outcome = call_tool(&p.session, "mcp", tool, arguments);
        assert!(outcome.held && outcome.error, "{tool}: {}", outcome.text);
        for part in [
            "Held back: This takes away parameters that gates of 1 sample use.",
            &format!("Bright (on {unmixed}, 1 sample)"),
            &format!("call {tool} again with confirmed: true"),
        ] {
            assert!(outcome.text.contains(part), "{tool}: {}", outcome.text);
        }
    }
    assert_eq!(p.labels(), labels);
    p.tool(
        "assign_compensation",
        json!({ "samples": [first[0]], "confirmed": true }),
    );
    let shown = p.tool("plate_gates", json!({ "plate": "Plate_001", "limit": 50 }));
    assert_eq!(shown["problems"].as_array().unwrap().len(), 1, "{shown}");
    let problem = shown["problems"][0]["problem"].as_str().unwrap();
    assert!(
        problem.starts_with(&format!("Bright: This sample has no parameter named {unmixed}.")),
        "{problem}"
    );
    assert!(problem.ends_with("and this sample has no matrix."), "{problem}");
    assert!(
        p.refused("assign_compensation", json!({ "matrix": matrix["id"] }))
            .contains("which samples")
    );
}

#[test]
fn a_plot_comes_back_as_a_picture_with_its_gates() {
    let p = plate("picture");
    let sample = ids(&p.tool("list_samples", json!({ "limit": 1 })))[0];
    let (area, side) = (p.at(sample, "FSC-A"), p.at(sample, "SSC-A"));
    p.tool(
        "add_gate",
        json!({ "sample": sample, "name": "Big", "gate": {
            "type": "rectangle", "x": area, "y": side,
            "x_range": { "min": 20_000.0, "max": 90_000.0 }, "y_range": { "min": 10_000.0 }
        } }),
    );
    assert!(
        p.labels()[0].starts_with("Add gate Big on Plate_001_A01"),
        "{:?}",
        p.labels()
    );

    let answer = mcp::handle(
        &p.session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "show_plot", "arguments": { "sample": sample, "x": area, "y": side }
        } }),
    )
    .unwrap();
    let content = answer["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 2, "{answer}");
    let said: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(said["well"], "A01");
    assert_eq!(said["events"], EVENTS);
    assert_eq!(said["gates"][0]["name"], "Big");
    assert_eq!(said["gates"][0]["drawn"], true);
    let tree = p.tool("gating_tree", json!({ "sample": sample }));
    assert_eq!(said["gates"][0]["count"], tree["populations"][0]["count"]);
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/png");
    // The first bytes of every PNG file, in base64.
    assert!(content[1]["data"].as_str().unwrap().starts_with("iVBORw0KGgo"));

    // The gate shows in the picture: without it the picture is another one.
    let picture = |p: &Plate| {
        call_tool(
            &p.session,
            "mcp",
            "show_plot",
            json!({ "sample": sample, "x": area, "y": side }),
        )
        .image
        .unwrap()
    };
    let with = picture(&p);
    if let Some(folder) = std::env::var_os("FLOWGO_KEEP_PICTURE") {
        fs::write(Path::new(&folder).join("plot.png"), &with).unwrap();
    }
    p.tool("undo", json!({}));
    assert_ne!(with, picture(&p));

    // A histogram, and a gate on another parameter that is not on it.
    p.tool("redo", json!({}));
    let stain = p.at(sample, "B1-A");
    let histogram = p.tool("show_plot", json!({ "sample": sample, "x": stain }));
    assert_eq!(histogram["gates"][0]["drawn"], false);
    p.refused("show_plot", json!({ "sample": sample, "x": 99 }));
}

/// The steps of the skill flowgo-plate-results, with only the arguments it
/// names: no parameter positions, no gate shapes and no columns.
#[test]
fn the_whole_plate_skill_needs_no_choice_of_axes_or_columns() {
    let p = plate("skill");
    let pick = json!({ "plate": "Plate_001" });
    let with = |more: Value| {
        let mut arguments = pick.clone();
        for (key, value) in more.as_object().unwrap() {
            arguments[key] = value.clone();
        }
        arguments
    };
    let few = p.tool("list_samples", json!({ "limit": 5 }));
    let first = ids(&few);
    let raw = p.tool("check_plate", pick.clone());
    assert_eq!(raw["nothing_to_look_at"], false);
    assert_eq!(raw["without_matrix"]["count"], 96);
    assert_eq!(raw["without_gates"]["count"], 96);
    assert!(p.refused("results_table", pick.clone()).contains("no gates yet"));
    let before = p.labels();

    p.tool("propose_controls", pick.clone());
    p.tool("begin_job", json!({ "label": "Unmix and gate Plate_001" }));
    let unmixed = p.tool(
        "unmix_plate",
        with(json!({ "controls": [
            { "sample": first[0], "use": "stain", "stain": "CD4" },
            { "sample": first[1], "use": "stain", "stain": "Live/Dead" },
            { "sample": first[2], "use": "unstained" },
        ], "method": "spectral" })),
    );
    assert_eq!(unmixed["assigned"], 96, "{unmixed}");

    // The unmixed stains are in the parameter list, so that an agent can
    // name them.
    let parameters = p.tool("sample_parameters", json!({ "sample": first[0] }));
    assert!(parameters.to_string().contains("AF 1"), "{parameters}");
    let dye = parameters["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["label"] == "Live/Dead")
        .unwrap_or_else(|| panic!("{parameters}"))
        .clone();
    assert_eq!(dye["calculated"], true);

    let gated = p.tool("auto_gate_samples", pick.clone());
    assert_eq!(gated["gated"], 96, "{gated}");
    // The plate has no map, so its cell lines cannot be told apart.
    assert_eq!(gated["notes"].as_array().unwrap().len(), 1, "{gated}");
    assert!(
        gated["notes"][0]
            .as_str()
            .unwrap()
            .starts_with("No plate map says")
    );
    assert_eq!(
        gated["steps_placed"],
        json!([
            { "kind": "cells", "x": "FSC-A", "y": "SSC-A" },
            { "kind": "single_cells", "x": "FSC-A", "y": "FSC-H" },
            { "kind": "live", "x": dye["name"], "y": "SSC-A" },
        ])
    );
    // The marked gates come grouped, as check_plate groups them.
    let to_check = &gated["to_check"];
    let in_groups: u64 = to_check["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["count"].as_u64().unwrap())
        .sum();
    assert_eq!(to_check["count"], in_groups, "{to_check}");
    let table = p.tool("results_table", with(json!({ "name": "Plate_001 results" })));
    assert_eq!(
        table["populations"],
        json!(["Cells", "Cells/Single Cells", "Cells/Single Cells/Live"])
    );
    // The cells' own glow is no stain and gets no column.
    assert_eq!(table["stains"].as_array().unwrap().len(), 2, "{table}");
    assert_eq!(table["columns"], 3 * 2 + 2);
    p.tool("end_job", json!({}));
    assert_eq!(p.labels().len(), before.len() + 1);

    // What check_plate lists is what the gating step marked.
    let checked = p.tool("check_plate", pick.clone());
    assert_eq!(checked["matrices"][0]["samples"], 96, "{checked}");
    assert!(checked["matrices"][0]["grade"].is_string());
    assert_eq!(checked["without_matrix"]["count"], 0);
    assert_eq!(checked["without_gates"]["count"], 0);
    assert_eq!(checked["gates_to_look_at"], gated["to_check"]);
    let groups = checked["gates_to_look_at"]["groups"].as_array().unwrap();
    let in_groups: u64 = groups.iter().map(|group| group["count"].as_u64().unwrap()).sum();
    assert_eq!(checked["gates_to_look_at"]["count"], in_groups);
    assert_eq!(checked["few_events"]["count"], 0);
    assert_eq!(checked["problems"]["count"], 0);

    // The rows are the plate's samples alone, without a group for them.
    let shown = p.tool("preview_table", with(json!({ "id": table["table"] })));
    let rows = shown["rows"].as_array().unwrap();
    assert_eq!(rows.iter().filter(|row| row["sample"].is_u64()).count(), 96);
    assert_eq!(shown["problems"], json!([]), "{shown}");
    assert_eq!(shown["next_offset"], Value::Null);
    // A page has the same rows, and the Mean of the whole table.
    let part = p.tool(
        "preview_table",
        with(json!({ "id": table["table"], "offset": 90, "limit": 4 })),
    );
    assert_eq!(part["rows"].as_array().unwrap()[..], rows[90..94]);
    assert_eq!(part["next_offset"], 94);
    assert_eq!(part["summary_of_all_rows"], shown["summary_of_all_rows"]);
    assert_eq!(part["summary_of_all_rows"][0]["label"], "Mean");
    let out = p.dir.join("skill.csv");
    p.tool("export_table", with(json!({ "id": table["table"], "path": out })));
    let text = fs::read_to_string(&out).unwrap();
    assert!(!text.contains("Plate_002"));
    assert_eq!(text.lines().filter(|line| line.contains("Plate_001")).count(), 96);

    // A second go leaves the gates alone, and a pick must be made.
    let again = p.tool("auto_gate_samples", pick);
    assert_eq!(again["gated"], 0);
    assert_eq!(again["skipped"]["count"], 96);
    for tool in ["auto_gate_samples", "results_table", "check_plate"] {
        assert!(p.refused(tool, json!({})).contains("which samples"), "{tool}");
        assert!(
            p.refused(tool, json!({ "plate": "nowhere" }))
                .contains("No sample"),
            "{tool}"
        );
    }
    p.tool("undo", json!({}));
    assert_eq!(p.labels(), before);
}

#[test]
fn a_plate_becomes_layouts_and_a_heat_map() {
    let p = plate("layouts");
    let pick = json!({ "plate": "Plate_001" });
    let with = |more: Value| {
        let mut all = pick.clone();
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        all
    };
    p.tool("auto_gate_samples", pick.clone());
    // One sample loses its gates, so it has nothing to show below Cells.
    let first = ids(&p.tool("list_samples", json!({ "limit": 3 })));
    let tree = p.tool("gating_tree", json!({ "sample": first[2] }));
    let cells = tree["populations"][0]["id"].clone();
    p.tool(
        "remove_gates",
        json!({ "sample": first[2], "ids": [cells], "confirmed": true }),
    );
    let before = p.labels();

    // The whole plate, a plot at each well's place, in one step of undo.
    let made = p.tool(
        "make_layout",
        with(json!({ "name": "Whole plate", "population": "Cells", "x": "FSC-A", "y": "SSC-A", "arrange": "plate" })),
    );
    assert_eq!(made["plots"], 95, "{made}");
    assert_eq!(made["without_the_population"]["count"], 1);
    assert_eq!(p.labels().len(), before.len() + 1);
    // The list stays short, however many plots a page has.
    let listed = p.tool("list_layouts", json!({}));
    assert_eq!(
        listed["layouts"][0]["plots"],
        json!({ "FSC-A against SSC-A": 95 }),
        "{listed}"
    );
    let Ok(flowgo_app::Reply::Json(stored)) = flowgo_app::dispatch(&p.session, "layouts.list", json!({}))
    else {
        panic!("no layouts");
    };
    let plots = |layout: &Value| -> Vec<Value> {
        layout["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["kind"] == "plot")
            .cloned()
            .collect()
    };
    let drawn = plots(&stored[0]);
    // A01 and A02 share a row, A01 and B01 a column, and nothing overlaps
    // or leaves the page.
    let (a01, a02, b01) = (&drawn[0], &drawn[1], &drawn[11]);
    assert_eq!(a01["y"], a02["y"]);
    assert_eq!(a01["x"], b01["x"]);
    assert!(a02["x"].as_f64().unwrap() > a01["x"].as_f64().unwrap() + a01["width"].as_f64().unwrap());
    for plot in &drawn {
        for (at, side, page) in [("x", "width", "width"), ("y", "height", "height")] {
            let end = plot[at].as_f64().unwrap() + plot[side].as_f64().unwrap();
            assert!(end < stored[0]["page"][page].as_f64().unwrap(), "{plot}");
        }
        assert_eq!(plot["layers"].as_array().unwrap().len(), 1);
    }
    let picture = call_tool(&p.session, "mcp", "show_layout", json!({ "id": made["layout"] }));
    let header: Value = serde_json::from_str(&picture.text).unwrap();
    assert_eq!(header["warnings"]["count"], 0, "{header}");
    let png = picture.image.unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    if let Ok(folder) = std::env::var("FLOWGO_TEST_PICTURES") {
        fs::write(Path::new(&folder).join("plate.png"), &png).unwrap();
    }

    // The gates below Cells are on it, and can be left off.
    assert_eq!(drawn[0]["gates"], true);
    let gated = header["plots_with_gates"].as_u64().unwrap();
    let plain = p.tool(
        "make_layout",
        with(json!({ "x": "FSC-A", "y": "SSC-A", "gates": false })),
    );
    let bare = call_tool(&p.session, "mcp", "show_layout", json!({ "id": plain["layout"] }));
    let bare: Value = serde_json::from_str(&bare.text).unwrap();
    assert_eq!(bare["plots_with_gates"], 0, "{bare}");
    p.tool("undo", json!({}));
    let all = p.tool(
        "make_layout",
        with(json!({ "x": "FSC-A", "y": "SSC-A", "arrange": "plate" })),
    );
    let shown = call_tool(&p.session, "mcp", "show_layout", json!({ "id": all["layout"] }));
    let shown_header: Value = serde_json::from_str(&shown.text).unwrap();
    // Every sample but the one whose gates were removed.
    assert_eq!(shown_header["plots_with_gates"], 95, "{shown_header} {gated}");
    if let Ok(folder) = std::env::var("FLOWGO_TEST_PICTURES") {
        fs::write(Path::new(&folder).join("plate-gates.png"), shown.image.unwrap()).unwrap();
    }
    p.tool("undo", json!({}));

    // An overlay of a few, by default for histograms.
    let over = p.tool(
        "make_layout",
        json!({ "samples": first, "x": "B1-A", "population": "Cells" }),
    );
    assert_eq!(
        (&over["plots"], &over["samples"]),
        (&json!(1), &json!(2)),
        "{over}"
    );
    let picture = call_tool(&p.session, "mcp", "show_layout", json!({ "id": over["layout"] }));
    if let Ok(folder) = std::env::var("FLOWGO_TEST_PICTURES") {
        fs::write(Path::new(&folder).join("overlay.png"), picture.image.unwrap()).unwrap();
    }
    let grid = p.tool(
        "make_layout",
        with(json!({ "x": "B1-A", "columns": 10, "count_axis": "count" })),
    );
    assert_eq!(grid["plots"], 96);
    let out = p.dir.join("overlay.pdf");
    p.tool("export_layout", json!({ "id": over["layout"], "path": out }));
    assert!(out.is_file());

    // What cannot be made says why, and stores nothing.
    let steps = p.labels();
    for (arguments, why) in [
        (json!({ "x": "FSC-A" }), "which samples"),
        (with(json!({})), "x axis"),
        (with(json!({ "x": "nothing" })), "nothing"),
        (with(json!({ "x": "SSC (Violet)-A" })), "There are SSC-A"),
        (with(json!({ "x": "FSC-A", "population": "Live" })), "whole path"),
        (with(json!({ "x": "FSC-A", "arrange": "overlay" })), "too many"),
        (
            with(json!({ "x": "FSC-A", "y": "SSC-A", "arrange": "overlay" })),
            "leave y out",
        ),
        (
            json!({ "name_contains": "_A01_", "x": "FSC-A", "arrange": "plate" }),
            "same well",
        ),
    ] {
        let said = p.refused("make_layout", arguments);
        assert!(said.contains(why), "{said}");
    }
    assert_eq!(p.labels(), steps);

    // The heat map has the plate's shape and the numbers of the gating tree.
    let heat = p.tool(
        "heat_map",
        with(json!({ "population": "Cells", "stat": "count" })),
    );
    assert_eq!(heat["rows"].as_array().unwrap().len(), 8, "{heat}");
    assert_eq!(heat["columns"].as_array().unwrap().len(), 13);
    let tree = p.tool("gating_tree", json!({ "sample": first[1] }));
    assert_eq!(heat["rows"][0][0], "A");
    assert_eq!(
        heat["rows"][0][2].as_f64(),
        tree["populations"][0]["count"].as_f64()
    );
    assert_eq!(heat["rows"][0][3], Value::Null);
    assert_eq!(heat["problems"]["count"], 1);
    assert!(heat["lowest"]["value"].as_f64() <= heat["highest"]["value"].as_f64());
    let both = p.tool(
        "heat_map",
        json!({ "name_contains": "_A01_", "stat": "median", "parameter": "b1-a" }),
    );
    assert_eq!(both["parameter"], "B1-A");
    assert_eq!(both["left_out_same_well"]["count"], 1);
    assert!(p.refused("heat_map", with(json!({ "stat": "median" }))).len() > 10);
    // The same map as a picture; a file that is there is not replaced unasked.
    let steps = p.labels();
    let bare = p.dir.join("heat");
    let export = |more: Value| {
        let mut all = with(json!({ "population": "Cells", "stat": "count", "path": bare }));
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        all
    };
    let saved = p.tool("export_heat_map", export(json!({})));
    let file = p.dir.join("heat.png");
    assert_eq!(saved["path"], json!(file));
    assert_eq!(saved["warnings"], json!(["1 well has no value."]));
    assert_eq!(&fs::read(&file).unwrap()[1..4], b"PNG");
    if let Ok(folder) = std::env::var("FLOWGO_TEST_PICTURES") {
        fs::copy(&file, Path::new(&folder).join("heat.png")).unwrap();
    }
    assert!(
        p.refused("export_heat_map", export(json!({})))
            .contains("would be replaced")
    );
    p.tool(
        "export_heat_map",
        export(json!({ "confirmed": true, "colors": "viridis", "reversed": true })),
    );
    assert!(
        p.refused(
            "export_heat_map",
            export(json!({ "confirmed": true, "colors": "pink" }))
        )
        .contains("viridis")
    );
    assert_eq!(p.labels(), steps);
    assert!(
        p.refused("heat_map", with(json!({ "stat": "freq_of" })))
            .contains("stat is one of")
    );
}

/// The items of a kind on a stored layout.
fn on_page(p: &Plate, layout: &Value, kind: &str) -> Vec<Value> {
    let Ok(flowgo_app::Reply::Json(stored)) = flowgo_app::dispatch(&p.session, "layouts.list", json!({}))
    else {
        panic!("no layouts");
    };
    let row = stored
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == *layout)
        .unwrap();
    row["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == kind)
        .cloned()
        .collect()
}

fn header(p: &Plate, arguments: Value) -> Value {
    let shown = call_tool(&p.session, "mcp", "show_layout", arguments);
    assert!(!shown.error, "{}", shown.text);
    assert!(shown.image.is_some());
    serde_json::from_str(&shown.text).unwrap()
}

fn columns(plots: &[Value]) -> usize {
    plots
        .iter()
        .map(|plot| plot["x"].to_string())
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

#[test]
fn a_layout_is_changed_step_by_step() {
    let p = plate("change");
    let first = ids(&p.tool("list_samples", json!({ "limit": 16 })));
    p.tool("auto_gate_samples", json!({ "samples": first[..15] }));

    // A grid keeps its form while what it shows changes.
    let made = p.tool(
        "make_layout",
        json!({ "samples": first[..10], "x": "FSC-A", "y": "SSC-A", "population": "Cells", "arrange": "grid" }),
    );
    let id = made["layout"].clone();
    let start = on_page(&p, &id, "plot");
    assert_eq!(columns(&start), 5);
    let steps = p.labels().len();
    let changed = p.tool(
        "change_layout",
        json!({ "id": id, "x": "B1-A", "y": "none", "population": "Cells/Single Cells", "gates": false, "count_axis": "count", "name": "Stains" }),
    );
    assert_eq!(changed["name"], "Stains", "{changed}");
    assert_eq!(p.labels().len(), steps + 1);
    let shown = header(&p, json!({ "id": id }));
    assert_eq!(shown["warnings"]["count"], 0, "{shown}");
    assert_eq!(shown["plots_with_gates"], 0);
    assert_eq!(shown["plots"]["count"], 10);
    let row = &shown["plots"]["list"][0];
    assert_eq!(row["x"], "B1-A");
    assert_eq!(row["y"], Value::Null);
    assert_eq!(row["samples"], json!([first[0]]));
    assert_eq!(row["population"], json!(["Cells/Single Cells"]));
    let after = on_page(&p, &id, "plot");
    assert_eq!(after[3]["x"], start[3]["x"]);
    assert_eq!(after[3]["y_mode"], "count");
    p.tool("undo", json!({}));
    assert_eq!(on_page(&p, &id, "plot"), start);

    // Samples come and go, and the grid closes up.
    p.tool(
        "change_layout",
        json!({ "id": id, "remove_samples": [first[0]], "add_samples": [first[10], first[11], first[1]] }),
    );
    let after = on_page(&p, &id, "plot");
    assert_eq!(after.len(), 11);
    assert_eq!(columns(&after), 5);
    assert_eq!(after[0]["layers"][0]["sample"], first[1]);
    assert_eq!(after[0]["x"], start[0]["x"]);
    let titles = on_page(&p, &id, "text");
    assert_eq!(titles.len(), 11);
    assert!(titles[10]["text"].as_str().unwrap().contains("A12"), "{titles:?}");

    // One without the population leaves the page, and the reply names it.
    let less = p.tool(
        "change_layout",
        json!({ "id": id, "population": "all events", "add_samples": [first[15]] }),
    );
    assert_eq!(less["plots"], 12, "{less}");
    let less = p.tool("change_layout", json!({ "id": id, "population": "Cells" }));
    assert_eq!(less["plots"], 11);
    assert_eq!(
        less["without_the_population"]["samples"][0]["sample"], first[15],
        "{less}"
    );

    // Set out at the wells' places, then as a grid again.
    p.tool("change_layout", json!({ "id": id, "arrange": "plate" }));
    assert_eq!(columns(&on_page(&p, &id, "plot")), 11);
    let ids_now: Vec<Value> = on_page(&p, &id, "plot")
        .iter()
        .map(|plot| plot["id"].clone())
        .collect();
    p.tool("change_layout", json!({ "id": id, "remove_plots": [ids_now[4]] }));
    let gap = on_page(&p, &id, "plot");
    // The place of the well that left stays empty.
    let x = |at: usize| gap[at]["x"].as_f64().unwrap();
    assert!(x(4) - x(3) > 1.5 * (x(3) - x(2)));
    p.tool("change_layout", json!({ "id": id, "columns": 3 }));
    assert_eq!(columns(&on_page(&p, &id, "plot")), 3);
    let same = p.tool("change_layout", json!({ "id": id, "columns": 3 }));
    assert_eq!(same["changed"], false);

    // One plot by its number.
    p.tool(
        "change_layout",
        json!({ "id": id, "plots": [ids_now[0]], "x": "B1-A" }),
    );
    let mixed = on_page(&p, &id, "plot");
    assert_eq!(
        (&mixed[0]["x_param"], &mixed[1]["x_param"]),
        (&json!("B1-A"), &json!("FSC-A"))
    );
    let said = p.refused("change_layout", json!({ "id": id, "add_samples": [first[12]] }));
    assert!(said.contains("different parameters"), "{said}");

    // An overlay takes samples as further curves in colours of their own.
    let over = p.tool(
        "make_layout",
        json!({ "samples": first[..2], "x": "B1-A", "population": "Cells" }),
    )["layout"]
        .clone();
    p.tool(
        "change_layout",
        json!({ "id": over, "remove_samples": [first[0]], "add_samples": [first[2], first[3]], "controls": [first[2]] }),
    );
    let plots = on_page(&p, &over, "plot");
    assert_eq!(plots.len(), 1);
    let layers = plots[0]["layers"].as_array().unwrap();
    assert_eq!(layers.len(), 3);
    assert_eq!(layers[1]["control"], true);
    assert_ne!(layers[0]["color"], layers[1]["color"]);
    assert_ne!(layers[1]["color"], layers[2]["color"]);
    assert_ne!(layers[0]["color"], layers[2]["color"]);
    let steps = p.labels();
    for (arguments, why) in [
        (json!({ "id": 9_999 }), "no layout"),
        (json!({ "id": over, "y": "SSC-A" }), "histograms"),
        (json!({ "id": over, "x": "nothing" }), "nothing"),
        (json!({ "id": over, "plots": [77] }), "no plot 77"),
        (json!({ "id": over, "remove_samples": [first[0]] }), "No plot"),
        (
            json!({ "id": over, "remove_samples": first[1..4] }),
            "No plot would",
        ),
        (json!({ "id": over, "controls": [first[9]] }), "add_samples"),
        (json!({ "id": over, "arrange": "grid" }), "more than one sample"),
        (json!({ "id": over, "add_samples": [9_999] }), "no sample"),
        (json!({ "id": over, "population": "Live" }), "whole path"),
    ] {
        let said = p.refused("change_layout", arguments);
        assert!(said.contains(why), "{why}: {said}");
    }
    assert_eq!(p.labels(), steps);
}

#[test]
fn a_page_a_person_arranged_keeps_its_places() {
    let p = plate("arranged");
    let first = ids(&p.tool("list_samples", json!({ "limit": 6 })));
    let made = p.tool(
        "make_layout",
        json!({ "samples": first[..4], "x": "FSC-A", "arrange": "grid" }),
    );
    let id = made["layout"].clone();
    let Ok(flowgo_app::Reply::Json(stored)) = flowgo_app::dispatch(&p.session, "layouts.list", json!({}))
    else {
        panic!("no layouts");
    };
    let store = |layout: &Value| {
        flowgo_app::dispatch(
            &p.session,
            "layouts.update",
            json!({ "id": id, "layout": layout, "label": "Move plot" }),
        )
        .unwrap()
    };
    // The second title says something else now, and the last plot is moved
    // away from its title.
    let mut layout = stored[0].clone();
    layout["items"][2]["text"] = json!("Treated");
    layout["items"][7]["y"] = json!(500.0);
    store(&layout);
    p.tool("change_layout", json!({ "id": id, "remove_samples": [first[0]] }));
    let left = on_page(&p, &id, "plot");
    assert_eq!(left.len(), 3);
    assert_eq!(left[0]["x"], layout["items"][3]["x"]);
    assert_eq!(left[2]["y"], 500.0);
    assert_eq!(on_page(&p, &id, "text").len(), 3);
    let said = p.refused("change_layout", json!({ "id": id, "add_samples": [first[4]] }));
    assert!(said.contains("arrange"), "{said}");
    // Asked to, FlowGo sets the page out again. The person's words stay.
    p.tool(
        "change_layout",
        json!({ "id": id, "add_samples": [first[4]], "arrange": "grid" }),
    );
    assert_eq!(on_page(&p, &id, "plot").len(), 4);
    let titles = on_page(&p, &id, "text");
    assert_eq!(titles[0]["text"], "Treated");
    assert!(titles[3]["text"].as_str().unwrap().contains("A05"), "{titles:?}");

    // A text that is no title would be covered.
    let Ok(flowgo_app::Reply::Json(stored)) = flowgo_app::dispatch(&p.session, "layouts.list", json!({}))
    else {
        panic!("no layouts");
    };
    let mut layout = stored[0].clone();
    layout["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": 900, "kind": "text", "x": 5.0, "y": 5.0, "text": "Figure 1", "size": 12.0 }));
    store(&layout);
    let said = p.refused("change_layout", json!({ "id": id, "columns": 1 }));
    assert!(said.contains("not the title"), "{said}");
    p.tool("change_layout", json!({ "id": id, "gates": false }));
    assert_eq!(on_page(&p, &id, "text").len(), 5);
}

#[test]
fn a_layout_is_repeated_over_a_plate() {
    let p = plate("repeat");
    let first = ids(&p.tool("list_samples", json!({ "limit": 6 })));
    p.tool("auto_gate_samples", json!({ "samples": first[..5] }));
    let made = p.tool(
        "make_layout",
        json!({ "samples": [first[0]], "x": "FSC-A", "y": "SSC-A", "population": "Cells", "arrange": "grid" }),
    );
    let id = made["layout"].clone();
    let steps = p.labels();
    // The title is the page's own sample, not the one the layout was made of.
    let svg = p.dir.join("page.svg");
    let report = p.tool(
        "repeat_layout",
        json!({ "id": id, "samples": first, "path": svg }),
    );
    assert_eq!(report["samples"], 6, "{report}");
    assert_eq!(report["files"]["count"], 6);
    // One sample has no gates.
    assert_eq!(report["warnings"]["count"], 1, "{report}");
    let second = fs::read_to_string(report["files"]["list"][1].as_str().unwrap()).unwrap();
    let same_as = |made: Value, page: &str| {
        let layout = p.tool("make_layout", made)["layout"].clone();
        let file = p.dir.join("one.svg");
        p.tool(
            "export_layout",
            json!({ "id": layout, "path": file, "confirmed": true }),
        );
        p.tool("undo", json!({}));
        assert!(page == fs::read_to_string(&file).unwrap(), "another page");
    };
    same_as(
        json!({ "samples": [first[1]], "x": "FSC-A", "y": "SSC-A", "population": "Cells", "arrange": "grid" }),
        &second,
    );
    // The files are not replaced unasked, though none has the name given.
    assert!(!svg.exists());
    let said = p.refused(
        "repeat_layout",
        json!({ "id": id, "samples": first, "path": svg }),
    );
    assert!(said.contains("6 files exist"), "{said}");
    p.tool(
        "repeat_layout",
        json!({ "id": id, "samples": first, "path": svg, "confirmed": true }),
    );

    // One file for the whole plate, and tiles on a sheet.
    let whole = p.tool(
        "repeat_layout",
        json!({ "id": id, "plate": "Plate_001", "path": p.dir.join("all.pdf") }),
    );
    assert_eq!(
        (&whole["pages"], &whole["files"]["count"]),
        (&json!(96), &json!(1)),
        "{whole}"
    );
    let tiles = json!({ "id": id, "samples": first[..5], "path": p.dir.join("tiles.png"), "arrange": "grid", "dpi": 72 });
    let sheet = p.tool("repeat_layout", tiles.clone());
    assert_eq!(sheet["files"]["count"], 1, "{sheet}");
    if let Ok(folder) = std::env::var("FLOWGO_TEST_PICTURES") {
        fs::copy(p.dir.join("tiles.png"), Path::new(&folder).join("tiles.png")).unwrap();
    }
    assert!(p.refused("repeat_layout", tiles).contains("would be replaced"));
    assert_eq!(p.labels(), steps);
    let page = header(&p, json!({ "id": id, "sample": first[5] }));
    assert_eq!(page["warnings"]["count"], 1, "{page}");

    // A control stays on every page; without one, two samples on a page
    // would be the same one twice.
    let over = p.tool(
        "make_layout",
        json!({ "samples": first[..2], "x": "B1-A", "population": "Cells" }),
    )["layout"]
        .clone();
    let path = p.dir.join("over.svg");
    let ask = json!({ "id": over, "samples": first[..5], "path": path });
    let said = p.refused("repeat_layout", ask.clone());
    assert!(said.contains("controls"), "{said}");
    p.tool("change_layout", json!({ "id": over, "controls": [first[0]] }));
    let report = p.tool("repeat_layout", ask);
    let third = fs::read_to_string(report["files"]["list"][2].as_str().unwrap()).unwrap();
    same_as(
        json!({ "samples": [first[0], first[2]], "x": "B1-A", "population": "Cells" }),
        &third,
    );
    assert!(
        p.refused("repeat_layout", json!({ "id": over, "path": path }))
            .contains("which samples")
    );
}
