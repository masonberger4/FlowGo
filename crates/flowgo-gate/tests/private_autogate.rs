//! Compares automatic gates with gates drawn by hand in real FlowJo
//! workspaces.
//!
//! Private lab data, so nothing here runs unless `FLOWGO_GATE_CASES` names a
//! case file written by `tools/reference/gating/wsp_cases.py`:
//!
//! ```text
//! FLOWGO_GATE_CASES=/tmp/cases.json cargo test --release -p flowgo-gate \
//!     --test private_autogate -- --nocapture
//! ```
//!
//! Every sample whose gates are a chain of three polygons (cells, single
//! cells, live) is gated again automatically on the same axes, twice: once
//! with one gate for each group of samples that share hand-drawn gates, and
//! once with gates fitted to each sample. The test prints how far each
//! automatic gate is from the hand-drawn one, per workspace:
//!
//! * the difference in frequency of parent, in percentage points, against
//!   the count FlowJo stored;
//! * the overlap of the two sets of events (F1: 1 is the same events).
//!
//! A hand-drawn gate is a judgement, so the numbers are a measure and only
//! a loose floor is asserted, and none for a workspace added with `--look`.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use flowgo_fcs::FcsFile;
use flowgo_fcs::scale::flowjo_value;
use flowgo_gate::{
    AutoGate, AutoSample, AutoStep, BiexSettings, Columns, EventMask, Gate, GatingTree, OWN_FIT_EVENTS,
    Placement, PopulationId, Pulse, Scale, Scales, auto_gate_chain, auto_gate_each,
};
use serde_json::Value;

/// One sample: its events on the gated parameters and its hand-drawn gates.
struct Well {
    columns: Vec<Vec<f64>>,
    scales: Scales,
    /// The x and y parameter of each of the three gates.
    axes: Vec<(usize, usize)>,
    drawn: GatingTree,
    /// FlowJo's stored count of each gate.
    stored: Vec<u64>,
    /// What the y axis of the single cells gate shows.
    pulse: Pulse,
    /// What the hand-drawn gates are, to tell groups apart.
    key: String,
}

fn scale_of(value: &Value) -> Option<Scale> {
    match value["kind"].as_str()? {
        "linear" => Scale::linear(value["min"].as_f64()?, value["max"].as_f64()?).ok(),
        "biex" => Scale::biex(BiexSettings {
            pos: value["pos"].as_f64()?,
            neg: value["neg"].as_f64()?,
            width_basis: value["width"].as_f64()?,
            max_range: value["max"].as_f64()?,
        })
        .ok(),
        _ => None,
    }
}

/// Reads a sample, or `None` when its gates are not a chain of three polygons.
fn well_of(sample: &Value) -> Option<Well> {
    let populations = sample["populations"].as_array()?;
    if populations.len() != 3 {
        return None;
    }
    let file = FcsFile::open(sample["fcs"].as_str()?).ok()?;
    let rescale = sample["rescale"].as_f64().unwrap_or(1.0);
    let mut names: Vec<String> = Vec::new();
    let mut scales = Scales::new();
    let mut drawn = GatingTree::new();
    let (mut axes, mut stored, mut key) = (Vec::new(), Vec::new(), String::new());
    for (at, population) in populations.iter().enumerate() {
        let parent = at.checked_sub(1);
        if population["parent"].as_str() != parent.and_then(|p| populations[p]["path"].as_str()) {
            return None;
        }
        let gate = &population["gate"];
        if gate["type"].as_str() != Some("polygon") {
            return None;
        }
        let mut id = |name: &Value| -> Option<usize> {
            let name = name.as_str()?;
            let id = names.iter().position(|n| n == name).unwrap_or_else(|| {
                names.push(name.to_owned());
                names.len() - 1
            });
            scales.set(id, scale_of(&sample["scales"][name])?);
            Some(id)
        };
        let (x, y) = (id(&gate["x"])?, id(&gate["y"])?);
        let vertices = gate["vertices"]
            .as_array()?
            .iter()
            .map(|p| Some([p[0].as_f64()?, p[1].as_f64()?]))
            .collect::<Option<Vec<_>>>()?;
        key.push_str(&gate["vertices"].to_string());
        let id = PopulationId(at as u64);
        drawn
            .add_gate(
                id,
                population["path"].as_str()?,
                parent.map(|p| PopulationId(p as u64)),
                Gate::polygon(x, y, vertices),
            )
            .ok()?;
        axes.push((x, y));
        stored.push(population["count"].as_u64()?);
    }
    let pulse = if names[axes[1].1].ends_with("-H") {
        Pulse::Height
    } else {
        Pulse::Width
    };
    let positions = names
        .iter()
        .map(|n| file.parameter_index(n))
        .collect::<Option<Vec<_>>>()?;
    let columns = file
        .read_columns::<f64>(&positions)
        .ok()?
        .into_iter()
        .map(|c| c.into_iter().map(|v| flowjo_value(v, rescale)).collect())
        .collect();
    Some(Well {
        columns,
        scales,
        axes,
        drawn,
        stored,
        pulse,
        key,
    })
}

fn overlap(a: &EventMask, b: &EventMask) -> u64 {
    a.words()
        .iter()
        .zip(b.words())
        .map(|(x, y)| u64::from((x & y).count_ones()))
        .sum()
}

/// The value a share `q` of the sorted values lie below.
fn quantile(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.sort_by(f64::total_cmp);
    values[((values.len() - 1) as f64 * q).round() as usize]
}

#[derive(Default)]
struct Measure {
    /// Per gate: differences in frequency of parent, in points.
    points: [Vec<f64>; 3],
    /// Per gate: overlap of the events with the hand-drawn gate's.
    overlap: [Vec<f64>; 3],
    /// Live events as a share of all events: automatic minus FlowJo's, in points.
    live_of_all: Vec<f64>,
    /// Per gate: samples whose gate is marked as worth a look.
    marked: [usize; 3],
    pooled: usize,
    valley: usize,
    spread: usize,
}

impl Measure {
    /// Adds one sample gated with `gates`.
    fn add(&mut self, well: &Well, gates: &[AutoGate]) {
        let mut source = Columns::new(well.columns.clone()).expect("columns");
        let drawn = well
            .drawn
            .evaluate(&well.scales, &mut source)
            .expect("the hand-drawn gates");
        let mut tree = GatingTree::new();
        for (at, found) in gates.iter().enumerate() {
            let parent = at.checked_sub(1).map(|p| PopulationId(p as u64));
            tree.add_gate(PopulationId(at as u64), &found.name, parent, found.gate.clone())
                .expect("an automatic gate");
        }
        let auto = tree
            .evaluate(&well.scales, &mut source)
            .expect("the automatic gates");
        let events = auto.event_count();
        let (mut auto_parent, mut stored_parent) = (events, events);
        for at in 0..3 {
            let id = PopulationId(at as u64);
            let (count, stored) = (auto.count(id).unwrap_or(0), well.stored[at]);
            assert_eq!(
                drawn.count(id),
                Some(stored),
                "the engine counts a hand-drawn gate as FlowJo does"
            );
            if auto_parent > 0 && stored_parent > 0 {
                self.points[at]
                    .push(100.0 * (count as f64 / auto_parent as f64 - stored as f64 / stored_parent as f64));
            }
            if count + stored > 0 {
                let both = overlap(auto.mask(id).expect("mask"), drawn.mask(id).expect("mask"));
                self.overlap[at].push(2.0 * both as f64 / (count + stored) as f64);
            }
            (auto_parent, stored_parent) = (count, stored);
        }
        if events > 0 {
            self.live_of_all
                .push(100.0 * (auto_parent as f64 - stored_parent as f64) / events as f64);
        }
        for (at, found) in gates.iter().enumerate() {
            self.marked[at] += usize::from(found.fit.check.is_some());
        }
        self.pooled += gates.iter().filter(|g| g.fit.pooled).count();
        match gates[2].fit.placement {
            Placement::Valley => self.valley += 1,
            _ => self.spread += 1,
        }
    }

    fn print(&mut self, label: &str, names: [&str; 3]) -> f64 {
        println!("  {label}");
        let mut lowest = f64::INFINITY;
        for (at, name) in names.iter().enumerate() {
            let mut points: Vec<f64> = self.points[at].iter().map(|p| p.abs()).collect();
            let overlap = &mut self.overlap[at];
            let middle = quantile(overlap, 0.5);
            lowest = lowest.min(middle);
            println!(
                "    {:<13} frequency of parent off by {:.2} points (median), {:.2} (9 in 10 within), {:.2} (worst); \
                 same events F1 {:.3} (median), {:.3} (1 in 10 below)",
                name,
                quantile(&mut points, 0.5),
                quantile(&mut points, 0.9),
                quantile(&mut points, 1.0),
                middle,
                quantile(overlap, 0.1),
            );
        }
        let mut live: Vec<f64> = self.live_of_all.iter().map(|p| p.abs()).collect();
        println!(
            "    live cells as a share of all events off by {:.2} points (median), {:.2} (9 in 10 within); \
             live split in a valley {}, beside one cluster {}; gates shared for want of events {}; gates marked to look at {:?}",
            quantile(&mut live, 0.5),
            quantile(&mut live, 0.9),
            self.valley,
            self.spread,
            self.pooled,
            self.marked,
        );
        lowest
    }
}

#[test]
fn automatic_gates_are_close_to_hand_drawn_ones() {
    let Some(path) = std::env::var_os("FLOWGO_GATE_CASES") else {
        eprintln!("FLOWGO_GATE_CASES is not set: no private workspaces checked");
        return;
    };
    let text = std::fs::read_to_string(&path).expect("read the case file");
    let cases: Value = serde_json::from_str(&text).expect("parse the case file");

    let mut lowest = f64::INFINITY;
    for set in cases["sets"].as_array().expect("sets") {
        let samples = set["samples"].as_array().expect("samples");
        let mut groups: BTreeMap<String, Vec<Well>> = BTreeMap::new();
        for well in samples.iter().filter_map(well_of) {
            groups.entry(well.key.clone()).or_default().push(well);
        }
        let wells: usize = groups.values().map(Vec::len).sum();
        println!(
            "{}: {wells} of {} samples have three nested polygon gates, in {} groups",
            set["label"].as_str().unwrap_or("?"),
            samples.len(),
            groups.len()
        );
        let (mut by_group, mut by_well) = (Measure::default(), Measure::default());
        let names = ["Cells", "Single Cells", "Live"];
        for group in groups.values() {
            let first = &group[0];
            let steps = [
                AutoStep::cells(first.axes[0].0, first.axes[0].1),
                AutoStep::single_cells(first.axes[1].0, first.axes[1].1, first.pulse),
                AutoStep::live(first.axes[2].0, first.axes[2].1),
            ];
            let mut sources: Vec<Columns> = group
                .iter()
                .map(|w| Columns::new(w.columns.clone()).expect("columns"))
                .collect();
            let mut pooled: Vec<AutoSample<'_, Columns>> = sources
                .iter_mut()
                .zip(group)
                .map(|(source, well)| AutoSample {
                    scales: &well.scales,
                    source,
                    parent: None,
                })
                .collect();
            let shared = auto_gate_chain(&steps, &mut pooled).expect("one gate for the group");
            let each = auto_gate_each(&steps, &mut pooled, OWN_FIT_EVENTS).expect("a gate for each sample");
            for (well, own) in group.iter().zip(&each) {
                by_group.add(well, &shared);
                by_well.add(well, own);
            }
        }
        if wells > 0 {
            let of_group = by_group.print("one gate for each group", names);
            let of_well = by_well.print("gates fitted to each sample", names);
            if set["look"].as_bool() != Some(true) {
                lowest = lowest.min(of_group).min(of_well);
            }
        }
    }
    assert!(
        lowest >= 0.85,
        "an automatic gate shares too few events with the hand-drawn one: median F1 {lowest:.3}"
    );
}
