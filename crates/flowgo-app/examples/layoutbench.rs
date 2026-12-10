//! Stress test of layouts: many pages of overlays over large samples.
//!
//! ```sh
//! cargo run --release -p flowgo-bench -- synth --out /tmp/synth --files 8 --events 1000000 --params 12
//! cargo run --release -p flowgo-app --example layoutbench -- /tmp/synth
//! ```
//!
//! It adds every FCS file of the folder to a new workspace, makes 10
//! layouts of 10 overlay plots each, every plot with one layer per sample
//! on a parameter of its own, and exports each layout at 300 dots per inch.
//! It prints the time of each export and, on Linux, the most memory the
//! process ever held.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stdout)]

use std::path::PathBuf;
use std::time::Instant;

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const PAGES: usize = 10;
const PLOTS: usize = 10;
const COLORS: [&str; 8] = [
    "#3b6fd4", "#d43b3b", "#2e9e5b", "#e08a1e", "#8a4fd0", "#17a2b8", "#c2369a", "#7a8a1f",
];

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

/// The most memory the process has held, in MiB. Linux only.
fn peak_mib() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kb: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024.0)
}

fn main() {
    let folder = PathBuf::from(std::env::args().nth(1).expect("a folder of FCS files"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .expect("the folder could not be read")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fcs")))
        .collect();
    files.sort();
    let dir = std::env::temp_dir().join(format!("flowgo-layoutbench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("bench.flowgo") }),
    );
    call(&session, "samples.add", json!({ "paths": files }));
    let samples = call(&session, "samples.list", json!({}));
    let samples = samples.as_array().unwrap();
    let events: u64 = samples.iter().map(|row| row["events"].as_u64().unwrap()).sum();
    let scales = call(&session, "scales.list", json!({ "sample": samples[0]["id"] }));
    let names: Vec<&str> = scales
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    println!(
        "{} samples, {events} events, {} parameters; {PAGES} pages of {PLOTS} plots, {} layers each",
        samples.len(),
        names.len(),
        samples.len()
    );
    println!(
        "memory before the first page: {:.0} MiB",
        peak_mib().unwrap_or(f64::NAN)
    );

    let started = Instant::now();
    for page in 0..PAGES {
        let id = call(&session, "layouts.create", json!({}))["ids"][0]
            .as_u64()
            .unwrap();
        let items: Vec<Value> = (0..PLOTS)
            .map(|plot| {
                let layers: Vec<Value> = samples
                    .iter()
                    .enumerate()
                    .map(|(k, row)| json!({ "sample": row["id"], "color": COLORS[k % COLORS.len()] }))
                    .collect();
                json!({
                    "id": plot + 1, "kind": "plot",
                    "x": 60.0 + 280.0 * (plot % 2) as f64, "y": 30.0 + 150.0 * (plot / 2) as f64,
                    "width": 200.0, "height": 70.0, "legend": false,
                    "x_param": names[(page + plot) % names.len()], "layers": layers,
                })
            })
            .collect();
        call(
            &session,
            "layouts.update",
            json!({ "id": id, "layout": { "name": format!("Page {page}"), "items": items } }),
        );
        let one = Instant::now();
        let report = call(
            &session,
            "layouts.export",
            json!({ "id": id, "path": dir.join(format!("page-{page}.png")), "dpi": 300.0 }),
        );
        assert_eq!(report["warnings"], json!([]));
        println!(
            "page {page}: {:.0} ms, {} by {} pixels, {} KB, peak memory {:.0} MiB",
            one.elapsed().as_secs_f64() * 1e3,
            report["width"],
            report["height"],
            report["bytes"].as_u64().unwrap() / 1024,
            peak_mib().unwrap_or(f64::NAN)
        );
    }
    println!("all pages: {:.1} s", started.elapsed().as_secs_f64());
    println!("{}", call(&session, "memory.stats", json!({})));
    let _ = std::fs::remove_dir_all(&dir);
}
