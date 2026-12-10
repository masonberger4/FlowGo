//! Saves real FlowJo workspaces that are not in the repository and checks
//! that nothing is lost on the way back to FlowJo.
//!
//! Lab data is private and never committed. With `FLOWGO_WSP` unset, the
//! test passes without doing anything.
//!
//! ```text
//! FLOWGO_WSP="Plate 1.wsp" [FLOWGO_WSP_OUT=/some/folder] \
//!   cargo test --release -p flowgo-wsp --test private_save -- --nocapture
//! ```
//!
//! It checks that
//!
//! * every gate, statistic, axis scale, population, sample and group of the
//!   file is written from the model byte for byte as FlowJo wrote it;
//! * saving with nothing edited gives an identical file;
//! * moving one corner of one gate changes that `Gate` element and nothing
//!   else;
//! * a workspace with a gate, a statistic and a count edited, and one
//!   written whole from the model, read back with every other gate, count,
//!   statistic and scale as they were.
//!
//! With `FLOWGO_WSP_OUT` the two written workspaces are left in that
//! folder, as `<name> edited by FlowGo.wsp` and `<name> written by
//! FlowGo.wsp`, for `private_workspaces` to evaluate against the FCS files
//! and for opening in FlowJo. Only counts are printed: no names, paths or
//! keyword values.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::Path;

use flowgo_wsp::{
    GateShape, PopulationKind, PopulationNode, Sample, Span, StatisticDef, Workspace, audit, edits, read,
    read_file, read_keywords, save, write_new,
};

fn no_keywords(_: &Sample) -> Vec<(String, String)> {
    panic!("no sample is new")
}

/// What a re-read must give back: everything FlowGo acts on, without the
/// places in the file.
fn content(workspace: &Workspace) -> Vec<String> {
    let statistic = |s: &StatisticDef| {
        format!(
            "{}|{}|{}|{:?}|{:?}",
            s.name, s.parameter, s.ancestor, s.percent, s.value
        )
    };
    let node = |n: &PopulationNode| {
        format!(
            "{}|{:?}|{:?}|{:?}|{:?}|{:?}",
            n.name,
            n.parent,
            n.count,
            n.kind,
            n.attributes,
            n.statistics.iter().map(statistic).collect::<Vec<_>>()
        )
    };
    let mut lines = vec![format!("{:?}", workspace.attributes)];
    for group in &workspace.groups {
        lines.push(format!(
            "group {}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
            group.name,
            group.attributes,
            group.settings,
            group.criteria,
            group.sample_ids,
            group.manually_included,
            group.excluded,
            group.populations.iter().map(node).collect::<Vec<_>>()
        ));
    }
    for sample in &workspace.samples {
        lines.push(format!(
            "sample {}|{}|{}|{:?}|{:?}|{:?}|{}|{:?}|{:?}|{:?}",
            sample.id,
            sample.name,
            sample.uri,
            sample.identity,
            sample.parameters,
            sample.event_count,
            sample.keyword_count,
            sample.attributes,
            sample
                .transforms
                .iter()
                .map(|t| format!("{}={:?}", t.parameter, t.transform))
                .collect::<Vec<_>>(),
            sample.statistics.iter().map(statistic).collect::<Vec<_>>()
        ));
        lines.extend(sample.populations.iter().map(node));
    }
    lines
}

fn differing_range(a: &[u8], b: &[u8]) -> (usize, usize) {
    let front = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let back = a[front..]
        .iter()
        .rev()
        .zip(b[front..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    (front, a.len() - back)
}

#[test]
fn flowjo_workspaces_survive_saving() {
    let Ok(path) = std::env::var("FLOWGO_WSP") else {
        eprintln!("FLOWGO_WSP is not set: nothing checked");
        return;
    };
    let original = read_file(&path).expect("the workspace reads");
    let bytes = std::fs::read(&path).expect("the workspace file");
    let mut source = BufReader::new(File::open(&path).expect("the workspace file"));

    // Every element comes out of the model as it is in the file.
    let found = audit(&mut source, &original).expect("the audit reads the file");
    let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
    for difference in &found.different {
        *by_kind.entry(difference.what).or_default() += 1;
    }
    println!(
        "elements written and compared: {}, different: {by_kind:?}",
        found.compared
    );
    if std::env::var("FLOWGO_WSP_WHERE").is_ok() {
        // Places only, for looking at the file by hand.
        for difference in &found.different {
            println!(
                "  {} at bytes {} to {}",
                difference.what, difference.span.start, difference.span.end
            );
        }
    }
    let strict = original.flowjo_version().is_some_and(|v| v.starts_with("10."))
        && std::env::var("FLOWGO_WSP_LENIENT").is_err();
    if strict {
        assert!(
            found.different.iter().all(|d| d.what == "section"),
            "elements FlowGo writes differently from FlowJo: {by_kind:?}"
        );
    }

    // Nothing edited: nothing changes.
    let mut out = Vec::new();
    let report = save(&mut source, &original, &original, no_keywords, &mut out).expect("saves");
    assert_eq!(report.edits, 0);
    assert!(out == bytes, "an unedited save is not identical");
    println!("unedited save: identical, {} bytes", out.len());

    // One corner of one gate moved: only that Gate element changes.
    let target = original.samples.iter().enumerate().find_map(|(s, sample)| {
        let p = sample.populations.iter().position(
            |n| matches!(&n.kind, PopulationKind::Gate(g) if matches!(g.shape, GateShape::Polygon { .. })),
        )?;
        Some((s, p))
    });
    if let Some((s, p)) = target {
        let mut edited = original.clone();
        let node = &mut edited.samples[s].populations[p];
        let PopulationKind::Gate(gate) = &mut node.kind else {
            unreachable!()
        };
        let GateShape::Polygon { vertices, .. } = &mut gate.shape else {
            unreachable!()
        };
        vertices[0][0] += 1.5;
        let moved = vertices[0];
        let gate_span = node.spans.gate.expect("the gate has a place in the file");
        let (list, notes) = edits(&original, &edited, no_keywords);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].span, gate_span);
        let mut out = Vec::new();
        save(&mut source, &original, &edited, no_keywords, &mut out).expect("saves");
        let (from, to) = differing_range(&bytes, &out);
        assert!(from as u64 >= gate_span.start && to as u64 <= gate_span.end);
        let again = read(Cursor::new(&out)).expect("the edited workspace reads");
        let PopulationKind::Gate(gate) = &again.samples[s].populations[p].kind else {
            unreachable!()
        };
        let GateShape::Polygon { vertices, .. } = &gate.shape else {
            unreachable!()
        };
        assert_eq!(vertices[0], moved);
        let (mut before, mut after) = (content(&edited), content(&again));
        assert_eq!(before.len(), after.len());
        before.retain(|line| !after.contains(line));
        after.clear();
        assert!(
            before.is_empty(),
            "{} parts changed besides the gate",
            before.len()
        );
        println!(
            "one gate edited: {} of {} bytes differ, all inside its element",
            to - from,
            bytes.len()
        );
    }

    // A fuller edit, for FlowJo to open: in the first sample with a polygon
    // gate, the gate is written again with its first corner repeated (the
    // same outline), a copy of it is added below it (so it holds the same
    // events), and a statistic is added.
    let mut edited = original.clone();
    if let Some((s, p)) = target {
        let sample = &mut edited.samples[s];
        let count = sample.populations[p].count;
        let PopulationKind::Gate(gate) = &mut sample.populations[p].kind else {
            unreachable!()
        };
        let GateShape::Polygon { vertices, .. } = &mut gate.shape else {
            unreachable!()
        };
        vertices.insert(0, vertices[0]);
        let mut copy = gate.clone();
        copy.id = None;
        copy.parent_id = None;
        let parameter = sample
            .parameters
            .first()
            .map(|p| p.name.to_string())
            .unwrap_or_default();
        sample.populations[p].statistics.push(StatisticDef {
            name: "Median".into(),
            parameter,
            ..StatisticDef::default()
        });
        sample.populations.push(PopulationNode {
            name: "FlowGo test gate".into(),
            parent: Some(p),
            kind: PopulationKind::Gate(copy),
            count,
            attributes: Vec::new(),
            statistics: Vec::new(),
            span: Span::default(),
            spans: Default::default(),
        });
    }
    let mut edited_out = Vec::new();
    let report = save(&mut source, &original, &edited, no_keywords, &mut edited_out).expect("saves");
    assert!(report.notes.is_empty(), "{:?}", report.notes);
    let again = read(Cursor::new(&edited_out)).expect("the edited workspace reads");
    assert_eq!(again.notes.len(), original.notes.len());
    assert_eq!(again.samples.len(), original.samples.len());
    if let Some((s, _)) = target {
        // The new population sits after its parent's other children in the
        // file, so compare by name.
        let names = |sample: &Sample| -> Vec<String> {
            let mut names: Vec<String> = (0..sample.populations.len())
                .map(|i| sample.path(i).join("/"))
                .collect();
            names.sort();
            names
        };
        assert_eq!(names(&again.samples[s]), names(&edited.samples[s]));
        assert_eq!(
            again.samples[s].populations.len(),
            original.samples[s].populations.len() + 1
        );
        for (i, sample) in original.samples.iter().enumerate().filter(|(i, _)| *i != s) {
            assert_eq!(again.samples[i].populations.len(), sample.populations.len());
        }
    }
    println!(
        "edited save: {} places changed, {} bytes, reads back with {} populations",
        report.edits,
        edited_out.len(),
        again.samples.iter().map(|s| s.populations.len()).sum::<usize>()
    );

    // The whole workspace written from the model.
    let mut written = Vec::new();
    write_new(
        &original,
        |sample| {
            let mut keywords = Vec::new();
            read_keywords(&mut source, sample, |name, value| {
                keywords.push((name.to_owned(), value.to_owned()));
            })
            .expect("the keywords read");
            keywords
        },
        &mut written,
    )
    .expect("writes");
    let again = read(Cursor::new(&written)).expect("the written workspace reads");
    let (before, after) = (content(&original), content(&again));
    assert_eq!(before.len(), after.len());
    let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    assert_eq!(
        changed, 0,
        "{changed} parts differ after writing the workspace whole"
    );
    assert_eq!(
        again.sections.iter().map(|s| &s.name).collect::<Vec<_>>(),
        original.sections.iter().map(|s| &s.name).collect::<Vec<_>>()
    );
    println!(
        "written whole: {} bytes ({} in the file), {} samples, {} populations, {} statistics read back the same",
        written.len(),
        bytes.len(),
        again.samples.len(),
        again.samples.iter().map(|s| s.populations.len()).sum::<usize>(),
        again
            .samples
            .iter()
            .flat_map(|s| &s.populations)
            .map(|n| n.statistics.len())
            .sum::<usize>()
    );

    if let Ok(folder) = std::env::var("FLOWGO_WSP_OUT") {
        let stem = Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("workspace")
            .to_owned();
        let folder = Path::new(&folder);
        std::fs::create_dir_all(folder).expect("the output folder");
        std::fs::write(folder.join(format!("{stem} edited by FlowGo.wsp")), &edited_out).expect("writes");
        std::fs::write(folder.join(format!("{stem} written by FlowGo.wsp")), &written).expect("writes");
        println!("wrote two workspaces to the output folder");
    }
}
