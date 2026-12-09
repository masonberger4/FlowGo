//! Reads every axis transform element of real FlowJo workspaces that are
//! not in the repository.
//!
//! `tools/reference/transforms/wsp_transforms.py` copies the transform
//! elements of one or more workspaces into a case file. For each element
//! this test checks three things: the element is read, written back it is
//! the same text (same attributes, same order, same digits), and its
//! settings build a scale a gate can be drawn on.
//!
//! Lab data is private and never committed. With `FLOWGO_TRANSFORM_CASES`
//! unset, the test passes without doing anything.
//!
//! ```text
//! python3 -I tools/reference/transforms/wsp_transforms.py /tmp/transforms.json "Plate 1.wsp"
//! FLOWGO_TRANSFORM_CASES=/tmp/transforms.json cargo test --release -p flowgo-gate --test private_transforms -- --nocapture
//! ```
//!
//! This checks how FlowJo's elements are read, not what FlowJo computes
//! from them: that needs a workspace with gates or statistics on the scale,
//! which `private_workspaces.rs` checks for linear and biexponential axes.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use flowgo_gate::{AxisSettings, Gate, GateError, Interval, Scales};
use serde_json::Value;

#[derive(Default)]
struct Tally {
    distinct: u64,
    elements: u64,
    same_text: u64,
    usable: u64,
}

#[test]
fn transform_elements_of_real_workspaces() {
    let Ok(path) = std::env::var("FLOWGO_TRANSFORM_CASES") else {
        return;
    };
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    let document: Value = serde_json::from_str(&text).unwrap();
    let mut failures = Vec::new();
    for workspace in document["workspaces"].as_array().unwrap() {
        let name = workspace["name"].as_str().unwrap();
        let mut kinds: BTreeMap<String, Tally> = BTreeMap::new();
        for item in workspace["elements"].as_array().unwrap() {
            let element = item["element"].as_str().unwrap();
            let count = item["count"].as_u64().unwrap();
            let attributes: Vec<(&str, &str)> = item["attributes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| (pair[0].as_str().unwrap(), pair[1].as_str().unwrap()))
                .collect();
            let tally = kinds.entry(element.to_owned()).or_default();
            tally.distinct += 1;
            tally.elements += count;

            let settings = match AxisSettings::from_wsp(element, &attributes) {
                Ok(settings) => settings,
                Err(GateError::UnsupportedScale(_)) => continue,
                Err(e) => {
                    failures.push(format!("{name}: {element} {attributes:?}: {e}"));
                    continue;
                }
            };
            let written = settings.to_wsp();
            let same = written.element == element
                && written.attributes.len() == attributes.len()
                && written
                    .attributes
                    .iter()
                    .zip(&attributes)
                    .all(|((n1, v1), (n2, v2))| n1 == n2 && v1 == v2);
            if same {
                tally.same_text += count;
            } else {
                failures.push(format!(
                    "{name}: {element} {attributes:?} is written back as {written:?}"
                ));
            }
            let drawn = Scales::from_settings([(0, settings)])
                .and_then(|scales| Gate::range(0, Interval::unbounded()).prepare(&scales));
            match drawn {
                Ok(_) => tally.usable += count,
                Err(e) => failures.push(format!("{name}: {element} {attributes:?}: {e}")),
            }
        }
        for (kind, tally) in &kinds {
            println!(
                "{name}: {kind}: {} elements ({} distinct), {} written back unchanged, {} usable as a gate axis",
                tally.elements, tally.distinct, tally.same_text, tally.usable
            );
        }
    }
    for failure in failures.iter().take(20) {
        println!("FAILED {failure}");
    }
    assert!(failures.is_empty(), "{} elements failed", failures.len());
}
