//! A check on a real FlowJo workspace, which is private data and so is not
//! in the repository. It runs only when `FLOWGO_WSP` names a `.wsp` file:
//!
//! ```sh
//! FLOWGO_WSP="/data/Plate 1.wsp" [FLOWGO_FCS_DIRS="/data/a:/data/b"] \
//!   cargo test --release -p flowgo-app --test private_flowjo -- --nocapture
//! ```
//!
//! The FCS files are looked for in the workspace's folder and in
//! `FLOWGO_FCS_DIRS`. It imports the workspace through the app, compares
//! FlowGo's count of every imported population with the count FlowJo
//! stored, and checks that saving the unchanged import for FlowJo gives
//! back the file byte for byte. Then it checks the groups and the layouts:
//! that each came in, and that a change made in FlowGo changes only its
//! own lines of FlowJo's file. It prints totals only.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use flowgo_wsp::layout::ChartSpec;
use serde_json::{Value, json};

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        Ok(Reply::Frame(_)) => panic!("{command} sent a frame"),
        Err(e) => panic!("{command} failed: {e}"),
    }
}

#[test]
fn a_real_workspace_imports_with_flowjos_counts_and_saves_unchanged() {
    let Some(wsp) = std::env::var_os("FLOWGO_WSP").map(PathBuf::from) else {
        eprintln!("FLOWGO_WSP is not set; nothing checked.");
        return;
    };
    let folders: Vec<PathBuf> = std::env::var_os("FLOWGO_FCS_DIRS")
        .map(|dirs| std::env::split_paths(&dirs).collect())
        .unwrap_or_default();
    let dir = std::env::temp_dir().join(format!("flowgo-private-flowjo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let session = Session::new(SessionConfig::under(dir.join("app")));

    let started = Instant::now();
    let preview = call(
        &session,
        "flowjo.inspect",
        json!({ "path": wsp, "folders": folders }),
    );
    let inspected = started.elapsed();
    println!(
        "{} samples: {} found, {} missing, {} ambiguous; {} populations, {} left out; inspected in {inspected:.2?}",
        preview["samples"].as_array().unwrap().len(),
        preview["found"],
        preview["missing"],
        preview["ambiguous"],
        preview["populations"],
        preview["left_out"],
    );

    let started = Instant::now();
    let report = call(
        &session,
        "flowjo.import",
        json!({ "path": wsp, "folders": folders, "target": dir.join("w.flowgo") }),
    );
    println!(
        "imported {} samples, {} populations, {} scales, {} matrices in {:.2?}; {} skipped",
        report["added"].as_array().unwrap().len(),
        report["populations"],
        report["scales"],
        report["matrices"],
        started.elapsed(),
        report["skipped"].as_array().unwrap().len(),
    );

    // FlowJo's counts, by its sample id, in the order of its populations.
    let stored: HashMap<&str, Vec<(Option<u64>, bool)>> = preview["samples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|sample| {
            (
                sample["id"].as_str().unwrap(),
                sample["populations"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| (row["count"].as_u64(), row["problem"].is_null()))
                    .collect(),
            )
        })
        .collect();
    let started = Instant::now();
    let (mut compared, mut equal, mut uncounted) = (0, 0, 0);
    for link in report["links"].as_array().unwrap() {
        let tree = call(&session, "gates.tree", json!({ "sample": link["sample"] }));
        let flowjo: Vec<Option<u64>> = stored[link["wsp"].as_str().unwrap()]
            .iter()
            .filter(|(_, imported)| *imported)
            .map(|(count, _)| *count)
            .collect();
        let flowgo = tree["populations"].as_array().unwrap();
        assert_eq!(
            flowgo.len(),
            flowjo.len(),
            "every imported population is in the tree"
        );
        for (row, wanted) in flowgo.iter().zip(flowjo) {
            match (row["count"].as_u64(), wanted) {
                (Some(count), Some(wanted)) => {
                    compared += 1;
                    equal += usize::from(count == wanted);
                }
                _ => uncounted += 1,
            }
        }
    }
    println!(
        "{equal} of {compared} counts equal FlowJo's ({uncounted} without a count) in {:.2?}",
        started.elapsed()
    );
    assert_eq!(equal, compared, "FlowGo's counts are FlowJo's");

    let started = Instant::now();
    let saved = call(&session, "flowjo.save", json!({ "path": dir.join("saved.wsp") }));
    let same = fs::read(dir.join("saved.wsp")).unwrap() == fs::read(&wsp).unwrap();
    println!(
        "saved in {:.2?}: {} elements changed, {} notes, identical to FlowJo's file: {same}",
        started.elapsed(),
        saved["changed"],
        saved["notes"].as_array().unwrap().len(),
    );
    assert!(same, "an unchanged import saves as the file FlowJo wrote");

    // Groups: each FlowJo group but "All Samples" is a FlowGo group with
    // the members that were imported and FlowJo's number of gates.
    let original = flowgo_wsp::read_file(&wsp).unwrap();
    let wsp_ids: std::collections::HashSet<&str> = report["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|link| link["wsp"].as_str())
        .collect();
    let groups = call(&session, "groups.list", json!({}));
    let groups = groups.as_array().unwrap();
    let theirs: Vec<&flowgo_wsp::Group> = original
        .groups
        .iter()
        .filter(|group| group.name != "All Samples")
        .collect();
    assert_eq!(groups.len(), theirs.len(), "every FlowJo group is imported");
    let (mut members, mut gates) = (0, 0);
    for group in &theirs {
        let ours = groups
            .iter()
            .find(|ours| ours["name"] == group.name.as_str())
            .expect("the group is in FlowGo under FlowJo's name");
        let imported = group
            .sample_ids
            .iter()
            .filter(|id| wsp_ids.contains(id.as_str()))
            .count();
        assert_eq!(ours["members"].as_array().unwrap().len(), imported);
        assert_eq!(ours["gates"], group.populations.len());
        members += imported;
        gates += group.populations.len();
    }
    println!(
        "{} groups imported with {members} memberships and {gates} group gates, as in FlowJo's file",
        theirs.len()
    );

    // A group made in FlowGo is added, and nothing else of the groups moves.
    let some: Vec<&Value> = report["added"].as_array().unwrap().iter().take(3).collect();
    call(
        &session,
        "groups.create",
        json!({ "name": "FlowGo private check", "live": false, "samples": some }),
    );
    let saved = call(
        &session,
        "flowjo.save",
        json!({ "path": dir.join("grouped.wsp") }),
    );
    let back = flowgo_wsp::read_file(dir.join("grouped.wsp")).unwrap();
    assert_eq!(back.groups.len(), original.groups.len() + 1);
    for (before, after) in original.groups.iter().zip(&back.groups) {
        assert_eq!(before.name, after.name);
        assert_eq!(before.settings, after.settings);
        assert_eq!(before.sample_ids, after.sample_ids);
        assert_eq!(before.criteria, after.criteria);
        assert_eq!(before.populations.len(), after.populations.len());
    }
    assert_eq!(back.groups.last().unwrap().sample_ids.len(), some.len());
    let grew = fs::metadata(dir.join("grouped.wsp")).unwrap().len() as i64
        - fs::metadata(&wsp).unwrap().len() as i64;
    println!(
        "a group made in FlowGo saved: {} elements changed, {} notes, file grew by {grew} bytes",
        saved["changed"],
        saved["notes"].as_array().unwrap().len(),
    );

    // Layouts: every FlowJo layout is a FlowGo layout with FlowJo's plots
    // and the layers whose samples and populations were imported.
    let layouts = call(&session, "layouts.list", json!({}));
    let layouts = layouts.as_array().unwrap();
    let theirs = original.layouts();
    assert_eq!(layouts.len(), theirs.len(), "every FlowJo layout is imported");
    assert_eq!(report["layouts"], theirs.len());
    let (mut plots, mut layers, mut their_layers, mut warnings) = (0, 0, 0, 0);
    for (ours, layout) in layouts.iter().zip(&theirs) {
        assert_eq!(ours["name"], layout.name().trim());
        let charts = layout.charts();
        let items = ours["items"].as_array().unwrap();
        assert_eq!(items.len(), charts.len(), "every plot of the layout is imported");
        for (item, chart) in items.iter().zip(&charts) {
            let spec = ChartSpec::of(chart.node());
            let from_imported = spec
                .layers
                .iter()
                .filter(|layer| wsp_ids.contains(layer.sample_id.as_str()))
                .count();
            let ours = item["layers"].as_array().unwrap().len();
            assert_eq!(
                ours, from_imported,
                "every layer of an imported sample is imported"
            );
            assert_eq!(item["x"], spec.frame[0]);
            assert_eq!(item["width"], spec.frame[2]);
            assert_eq!(item["x_param"], spec.x.as_str());
            plots += 1;
            layers += ours;
            their_layers += spec.layers.len();
        }
        match dispatch(&session, "layouts.render", json!({ "id": ours["id"] })) {
            Ok(Reply::Frame(frame)) => {
                warnings += frame.header["warnings"].as_array().map_or(0, Vec::len);
            }
            other => panic!("layouts.render gave {other:?}"),
        }
    }
    println!(
        "{} layouts imported with {plots} plots and {layers} of FlowJo's {their_layers} layers; {warnings} \
         warnings when drawn",
        theirs.len()
    );
    assert_eq!(warnings, 0, "every imported layer can be drawn");

    // A plot moved and a layer recoloured in FlowGo change their own
    // lines of FlowJo's file and no other.
    let lines = |path: &std::path::Path| -> Vec<Vec<u8>> {
        fs::read(path)
            .unwrap()
            .split(|byte| *byte == b'\n')
            .map(<[u8]>::to_vec)
            .collect()
    };
    let with_layer = layouts
        .iter()
        .position(|layout| !layout["items"][0]["layers"][0].is_null());
    if let Some(at) = with_layer {
        let mut changed = layouts[at].clone();
        let x = changed["items"][0]["x"].as_f64().unwrap() + 10.0;
        changed["items"][0]["x"] = json!(x);
        changed["items"][0]["layers"][0]["color"] = json!("#123456");
        call(
            &session,
            "layouts.update",
            json!({ "id": changed["id"], "layout": changed }),
        );
        let saved = call(&session, "flowjo.save", json!({ "path": dir.join("moved.wsp") }));
        let (before, after) = (lines(&dir.join("grouped.wsp")), lines(&dir.join("moved.wsp")));
        assert_eq!(before.len(), after.len(), "no line is added or removed");
        let differ = before.iter().zip(&after).filter(|(old, new)| old != new).count();
        println!(
            "a plot moved and a layer recoloured: {differ} lines of the file differ, {} notes",
            saved["notes"].as_array().unwrap().len()
        );
        // The plot's start tag, its window position and the layer's colour.
        assert!(differ <= 3, "{differ} lines differ");
        let back = flowgo_wsp::read_file(dir.join("moved.wsp")).unwrap();
        let spec = ChartSpec::of(back.layouts()[at].charts()[0].node());
        assert_eq!(spec.frame[0], x);
        let was = ChartSpec::of(theirs[at].charts()[0].node());
        assert_eq!(spec.layers.len(), was.layers.len());
        assert_eq!(spec.frame[1..], was.frame[1..]);

        // A layout made in FlowGo is added after FlowJo's.
        let made = call(
            &session,
            "layouts.create",
            json!({ "name": "FlowGo private check" }),
        );
        let mut plot = changed["items"][0].clone();
        plot["id"] = json!(1);
        call(
            &session,
            "layouts.update",
            json!({ "id": made["ids"][0], "layout": {
                "name": "FlowGo private check",
                "page": { "width": 612.0, "height": 792.0 },
                "items": [plot],
            }}),
        );
        let saved = call(&session, "flowjo.save", json!({ "path": dir.join("made.wsp") }));
        let back = flowgo_wsp::read_file(dir.join("made.wsp")).unwrap();
        let now = back.layouts();
        assert_eq!(now.len(), theirs.len() + 1);
        let new = ChartSpec::of(now[theirs.len()].charts()[0].node());
        assert_eq!(new.layers.len(), layers_of(&changed));
        let (before, after) = (lines(&dir.join("moved.wsp")), lines(&dir.join("made.wsp")));
        let kept = before
            .iter()
            .zip(&after)
            .take_while(|(old, new)| old == new)
            .count();
        println!(
            "a layout made in FlowGo saved: {} lines added after {kept} unchanged lines, {} notes",
            after.len() - before.len(),
            saved["notes"].as_array().unwrap().len()
        );
    } else {
        println!("no layout of the workspace has a plot with a layer FlowGo imported; edits not checked");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The number of layers of a layout's first plot.
fn layers_of(layout: &Value) -> usize {
    layout["items"][0]["layers"].as_array().map_or(0, Vec::len)
}
