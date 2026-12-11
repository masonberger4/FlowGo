//! Saves the hand-written workspace of `data/synthetic.xml` after edits of
//! every kind, reads the result back and checks that the edit is there and
//! that nothing else moved. Then writes workspaces whole, from the model.
//!
//! Nothing in it is lab data: the names, numbers and events are made up.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Cursor;
use std::sync::Arc;

use flowgo_comp::SpilloverMatrix;
use flowgo_wsp::layout::{
    ChartSpec, FigIds, LayerSpec, TextSpec, layers_of, new_chart, new_editor, new_layout, new_text,
    update_chart, update_text,
};
use flowgo_wsp::{
    AxisTransform, GateDef, GateDimension, GateShape, Group, Matrix, NodeSpans, ParameterName,
    PopulationKind, PopulationNode, Sample, Section, Span, StatisticDef, TransformDef, Workspace, XmlNode,
    audit, edits, read, read_keywords, save, write_new,
};

const WORKSPACE: &str = include_str!("data/synthetic.xml");

fn original() -> Workspace {
    read(WORKSPACE.as_bytes()).expect("the synthetic workspace reads")
}

fn no_keywords(_: &Sample) -> Vec<(String, String)> {
    panic!("no sample is new")
}

/// Saves `edited` over the synthetic workspace and returns the text.
fn saved(edited: &Workspace) -> String {
    let mut out = Vec::new();
    let report = save(
        &mut Cursor::new(WORKSPACE.as_bytes()),
        &original(),
        edited,
        no_keywords,
        &mut out,
    )
    .expect("the workspace saves");
    assert!(report.notes.is_empty(), "{:?}", report.notes);
    String::from_utf8(out).expect("the saved workspace is UTF-8")
}

fn reread(text: &str) -> Workspace {
    let workspace = read(text.as_bytes()).expect("the saved workspace reads");
    assert!(
        workspace.notes.len() <= original().notes.len(),
        "{:?}",
        workspace.notes
    );
    workspace
}

fn statistic(s: &StatisticDef) -> String {
    format!(
        "{}|{}|{}|{:?}|{:?}",
        s.name, s.parameter, s.ancestor, s.percent, s.value
    )
}

/// What a tree holds, whatever the order of its nodes and wherever they
/// are in the file. Gate ids are left out, since a new gate gets its id
/// when it is written.
fn tree(nodes: &[PopulationNode], path: impl Fn(usize) -> String) -> Vec<String> {
    let mut lines: Vec<String> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let kind = match &node.kind {
                PopulationKind::Gate(gate) => format!(
                    "{:?} inside={} resolution={:?}",
                    gate.shape, gate.events_inside, gate.resolution
                ),
                other => format!("{other:?}"),
            };
            format!(
                "{} #{:?} {kind} {:?}",
                path(index),
                node.count,
                node.statistics.iter().map(statistic).collect::<Vec<_>>()
            )
        })
        .collect();
    lines.sort();
    lines
}

/// What a workspace holds that FlowGo acts on, without places in the file.
fn content(workspace: &Workspace) -> Vec<String> {
    let mut lines = vec![format!("{:?}", workspace.attributes)];
    for matrix in &workspace.matrices {
        lines.push(format!("matrix listed={} {:?}", matrix.listed, matrix.matrix));
    }
    for group in &workspace.groups {
        lines.push(format!(
            "group {} {:?} {:?} {:?} {:?} {:?} {:?}",
            group.name,
            group.criteria,
            group.sample_ids,
            group.manually_included,
            group.excluded,
            group.statistics.iter().map(statistic).collect::<Vec<_>>(),
            tree(&group.populations, |i| path(&group.populations, i)),
        ));
    }
    for sample in &workspace.samples {
        lines.push(format!(
            "sample {} {} {} {:?} {:?} {:?} {:?}",
            sample.id,
            sample.name,
            sample.uri,
            sample.event_count,
            workspace.matrix_of(sample),
            sample
                .transforms
                .iter()
                .map(|t| format!("{}={:?}", t.parameter, t.transform))
                .collect::<Vec<_>>(),
            sample.statistics.iter().map(statistic).collect::<Vec<_>>(),
        ));
        lines.extend(tree(&sample.populations, |i| sample.path(i).join("/")));
    }
    for section in &workspace.sections {
        lines.push(format!("section {}", section.name));
    }
    lines
}

/// Compares two lists and shows only what differs.
fn assert_same(got: &[String], wanted: &[String]) {
    let missing: Vec<&String> = wanted.iter().filter(|line| !got.contains(line)).collect();
    let extra: Vec<&String> = got.iter().filter(|line| !wanted.contains(line)).collect();
    assert!(
        missing.is_empty() && extra.is_empty() && got.len() == wanted.len(),
        "wanted but not read back: {missing:#?}\nread back but not wanted: {extra:#?}"
    );
}

fn path(nodes: &[PopulationNode], index: usize) -> String {
    let mut names = vec![nodes[index].name.as_str()];
    let mut at = nodes[index].parent;
    while let Some(parent) = at {
        names.push(&nodes[parent].name);
        at = nodes[parent].parent;
    }
    names.reverse();
    names.join("/")
}

fn find(sample: &Sample, name: &str) -> usize {
    sample
        .populations
        .iter()
        .position(|n| n.name == name)
        .unwrap_or_else(|| panic!("no population {name}"))
}

fn gate(shape: GateShape) -> PopulationKind {
    PopulationKind::Gate(GateDef {
        id: None,
        parent_id: None,
        shape,
        events_inside: true,
        // A gate FlowGo writes without one gets FlowJo's 256.
        resolution: Some(256),
        attributes: Vec::new(),
    })
}

fn population(name: &str, parent: Option<usize>, kind: PopulationKind, count: u64) -> PopulationNode {
    PopulationNode {
        name: name.into(),
        parent,
        kind,
        count: Some(count),
        attributes: Vec::new(),
        statistics: Vec::new(),
        span: Span::default(),
        spans: NodeSpans::default(),
    }
}

fn polygon() -> GateShape {
    GateShape::Polygon {
        x: "FSC-A".into(),
        y: "SSC-A".into(),
        vertices: vec![
            [10.0, 20.5],
            [300.25, 20.5],
            [300.25, 0.30000000000000004],
            [-12.5, 1e-7],
        ],
    }
}

fn rectangle(axes: &[(&str, Option<f64>, Option<f64>)]) -> GateShape {
    GateShape::Rectangle {
        dimensions: axes
            .iter()
            .map(|(parameter, min, max)| GateDimension {
                parameter: (*parameter).into(),
                min: *min,
                max: *max,
            })
            .collect(),
    }
}

fn ellipse() -> GateShape {
    GateShape::Ellipse {
        x: "FSC-A".into(),
        y: "SSC-A".into(),
        foci: [[60.5, 80.0], [100.0, 80.25]],
        edge: vec![[40.0, 80.0], [120.0, 80.0], [80.0, 60.0], [80.0, 100.0]],
        distance: 82.5,
    }
}

fn median(parameter: &str, value: Option<f64>) -> StatisticDef {
    StatisticDef {
        name: "Median".into(),
        parameter: parameter.into(),
        value,
        ..StatisticDef::default()
    }
}

fn gate_ids(text: &str) -> Vec<String> {
    text.split("gating:id=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap_or_default().to_owned())
        .collect()
}

fn line_count(text: &str) -> usize {
    text.lines().count()
}

#[test]
fn saving_nothing_changes_nothing() {
    let workspace = original();
    let (list, notes) = edits(&workspace, &workspace, no_keywords);
    assert!(list.is_empty() && notes.is_empty());
    assert_eq!(saved(&workspace), WORKSPACE);
}

#[test]
fn an_edited_gate_changes_only_its_element() {
    let before = original();
    let mut edited = before.clone();
    let cells = find(&edited.samples[0], "Cells");
    let PopulationKind::Gate(def) = &mut edited.samples[0].populations[cells].kind else {
        panic!("Cells is a gate")
    };
    let GateShape::Polygon { vertices, .. } = &mut def.shape else {
        panic!("Cells is a polygon")
    };
    vertices[1] = [123.456, -7.5];
    vertices.push([1e-9, 2.5e12]);

    let span = before.samples[0].populations[cells]
        .spans
        .gate
        .expect("the gate's place");
    let (list, _) = edits(&before, &edited, no_keywords);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].span, span);

    let text = saved(&edited);
    let (start, end) = (span.start as usize, span.end as usize);
    assert_eq!(&text[..start], &WORKSPACE[..start]);
    assert!(text.ends_with(&WORKSPACE[end..]));
    assert!(text.contains("data-type:value=\"123.456\""));
    assert!(text.contains("data-type:value=\"0.000000001\""));
    assert!(text.contains("data-type:value=\"2500000000000\""));
    // The id, the look of the gate and the other corners stay.
    let rewritten = &text[start..text.len() - (WORKSPACE.len() - end)];
    assert!(rewritten.starts_with("<Gate gating:id=\"ID1\" >"));
    assert!(rewritten.contains(
        "annoOffsetX=\"0\"  tint=\"#000000\"  userDefined=\"1\"  quadId=\"-1\"  gateResolution=\"256\" >"
    ));
    assert_same(&content(&reread(&text)), &content(&edited));
}

#[test]
fn names_counts_and_statistics_are_edited_in_place() {
    let before = original();
    let mut edited = before.clone();
    let sample = &mut edited.samples[0];
    sample.event_count = Some(7);
    sample.name = "Renamed & <kept>.fcs".into();
    sample.statistics[0].value = Some(451.5);
    let low = find(sample, "Low");
    sample.populations[low].name = "Lower \"half\"".into();
    sample.populations[low].count = Some(3);
    sample.populations[low].statistics.remove(1);
    sample.populations[low].statistics[0].value = None;
    let cells = find(sample, "Cells");
    sample.populations[cells].statistics[1].parameter = "SSC-A".into();
    sample.populations[cells]
        .statistics
        .push(median("FL1-A", Some(12.25)));
    sample.populations[cells].statistics.push(StatisticDef {
        name: "Percentile".into(),
        parameter: "FL1-A".into(),
        percent: Some(95.0),
        ..StatisticDef::default()
    });
    let high = find(sample, "High");
    sample.populations[high]
        .statistics
        .push(median("FSC-A", Some(123456.789)));

    let text = saved(&edited);
    let again = reread(&text);
    assert_same(&content(&again), &content(&edited));
    // A statistic FlowGo adds looks like one of FlowJo's.
    assert!(text.contains(
        "<Statistic name=\"Median\"  annotation=\"\"  owningGroup=\"\"  expanded=\"1\"  sortPriority=\"5\"  \
         id=\"FL1-A\"  ancestor=\"\"  correlate=\"\"  value=\"12.25\" />"
    ));
    assert!(text.contains("percent=\"95\"  value=\"NaN\" />"));
    assert!(text.contains("name=\"Lower &quot;half&quot;\""));
    // What FlowJo wrote on the elements stays, plot settings included.
    assert!(text.contains("owningGroup=\"Stained\"  expanded=\"1\"  sortPriority=\"10\"  count=\"4\" >"));
    assert!(text.contains("<Graph smoothing=\"0\"  type=\"Pseudocolor\" >"));
    // Only lines that hold an edit differ.
    let changed = WORKSPACE.lines().filter(|line| !text.contains(line)).count();
    assert_eq!(changed, 6);
    // One statistic removed, two added to a list, one added in a new list.
    assert_eq!(line_count(&text), line_count(WORKSPACE) - 1 + 2 + 3);
}

#[test]
fn populations_of_every_kind_are_added() {
    let before = original();
    let mut edited = before.clone();
    let sample = &mut edited.samples[0];
    let cells = find(sample, "Cells");
    let high = find(sample, "High");
    let at = sample.populations.len();
    sample.populations.extend([
        population("Polygon", Some(cells), gate(polygon()), 3),
        population(
            "Box",
            Some(at),
            gate(rectangle(&[
                ("FSC-A", Some(1.5), Some(700.0)),
                ("SSC-A", None, Some(650.25)),
            ])),
            2,
        ),
        population(
            "Range",
            Some(at + 1),
            gate(rectangle(&[("FL1-A", Some(10.0), None)])),
            1,
        ),
        population("Oval", Some(high), gate(ellipse()), 1),
        population("Not box", Some(at), PopulationKind::Not(vec!["Box".into()]), 1),
        population(
            "Either",
            None,
            PopulationKind::Or(vec!["Cells/Low".into(), "Cells/High".into()]),
            3,
        ),
        population(
            "Both",
            None,
            PopulationKind::And(vec!["Cells".into(), "Either".into()]),
            3,
        ),
    ]);
    sample.populations[at + 2]
        .statistics
        .push(median("FL1-A", Some(55.0)));
    let PopulationKind::Gate(outside) = &mut sample.populations[at + 3].kind else {
        unreachable!()
    };
    outside.events_inside = false;
    outside.resolution = Some(512);
    // The second sample has an empty list of populations.
    edited.samples[1].populations.extend([
        population("First", None, gate(polygon()), 5),
        population(
            "Second",
            Some(0),
            gate(rectangle(&[("FSC-A", Some(0.0), Some(1.0))])),
            0,
        ),
    ]);
    edited.samples[1].statistics.push(median("FSC-A", None));

    let text = saved(&edited);
    let again = reread(&text);
    assert_same(&content(&again), &content(&edited));
    assert_eq!(
        again.samples[0].path(find(&again.samples[0], "Range")).join("/"),
        "Cells/Polygon/Box/Range"
    );

    // Every gate has its own id, and a nested new gate names its parent's.
    let ids = gate_ids(&text);
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len());
    assert_eq!(ids.len(), gate_ids(WORKSPACE).len() + 6);
    let id_of = |name: &str| {
        let sample = &again.samples[0];
        match &sample.populations[find(sample, name)].kind {
            PopulationKind::Gate(def) => (def.id.clone().expect("an id"), def.parent_id.clone()),
            _ => panic!("{name} is a gate"),
        }
    };
    assert_eq!(id_of("Polygon").1.as_deref(), Some("ID1"));
    assert_eq!(id_of("Box").1, Some(id_of("Polygon").0));
    assert_eq!(id_of("Range").1, Some(id_of("Box").0));
    assert_eq!(id_of("Oval").1.as_deref(), Some("ID3"));

    // New elements look like FlowJo's.
    assert!(text.contains(
        "<Population name=\"Polygon\"  annotation=\"\"  owningGroup=\"\"  expanded=\"1\"  sortPriority=\"10\"  count=\"3\" >"
    ));
    assert!(text.contains(
        "<gating:PolygonGate eventsInside=\"1\"  annoOffsetX=\"0\"  annoOffsetY=\"0\"  tint=\"#000000\"  \
         isTinted=\"0\"  lineWeight=\"Normal\"  userDefined=\"1\"  quadId=\"-1\"  gateResolution=\"256\" >"
    ));
    assert!(text.contains("<gating:dimension gating:min=\"1.5\"  gating:max=\"700\" >"));
    assert!(text.contains("<gating:dimension gating:max=\"650.25\" >"));
    assert!(text.contains("<gating:EllipsoidGate gating:distance=\"82.5\"  eventsInside=\"0\""));
    assert!(text.contains("gateResolution=\"512\" >"));
    assert!(text.contains("<Dependent name=\"Cells/Low\" />"));
    assert!(text.contains("<Axis dimension=\"x\"  name=\"FL1-A\"  label=\"\"  auto=\"auto\" />"));
    // Nothing of the file is lost: every line of it is still there.
    let lost: Vec<&str> = WORKSPACE.lines().filter(|line| !text.contains(line)).collect();
    assert_eq!(lost, ["        <Subpopulations/>"]);
}

#[test]
fn removed_populations_and_statistics_leave_no_gap() {
    let before = original();
    let mut edited = before.clone();
    let sample = &mut edited.samples[0];
    // "Curly" has a child, which goes with it.
    let curly = find(sample, "Curly");
    let below = find(sample, "Below curly");
    let removed = &WORKSPACE[before.samples[0].populations[curly].span.start as usize
        ..before.samples[0].populations[curly].span.end as usize];
    assert!(removed.contains("Below curly"));
    for index in [below, curly] {
        sample.populations.remove(index);
        for node in &mut sample.populations {
            node.parent = node.parent.map(|p| if p > index { p - 1 } else { p });
        }
    }
    sample.statistics.clear();

    let text = saved(&edited);
    assert_same(&content(&reread(&text)), &content(&edited));
    assert_eq!(line_count(&text), line_count(WORKSPACE) - line_count(removed) - 1);
    assert!(text.lines().all(|line| !line.trim().is_empty()));
    assert!(!text.contains("Curly"));
}

#[test]
fn a_population_moves_to_another_parent() {
    let before = original();
    let mut edited = before.clone();
    let sample = &mut edited.samples[0];
    let (low, high) = (find(sample, "Low"), find(sample, "High"));
    // "High" comes after "Low" in the list, so it can be its child.
    assert!(low < high);
    sample.populations[high].parent = Some(low);

    let text = saved(&edited);
    let again = reread(&text);
    assert_same(&content(&again), &content(&edited));
    assert_eq!(
        again.samples[0].path(find(&again.samples[0], "High")).join("/"),
        "Cells/Low/High"
    );
    assert_eq!(gate_ids(&text).iter().filter(|id| *id == "ID3").count(), 1);
}

#[test]
fn axis_scales_are_edited_added_and_removed() {
    let before = original();
    let mut edited = before.clone();
    let transforms = &mut edited.samples[0].transforms;
    let count = transforms.len();
    assert!(count >= 3);
    let mut first = (*transforms[0].transform).clone();
    first.attributes[0].1 = "-321.5".into();
    transforms[0].transform = Arc::new(first);
    transforms.remove(1);
    transforms.push(AxisTransform {
        parameter: "Comp-New-A".into(),
        transform: Arc::new(TransformDef {
            element: "transforms:biex".into(),
            attributes: vec![
                ("transforms:length".into(), "256".into()),
                ("transforms:maxRange".into(), "262144".into()),
                ("transforms:neg".into(), "0".into()),
                ("transforms:width".into(), "-100".into()),
                ("transforms:pos".into(), "4.5".into()),
            ],
        }),
        span: Span::default(),
    });
    // A sample without scales gets a list of them.
    edited.samples[1].transforms.clear();

    let text = saved(&edited);
    let again = reread(&text);
    assert_same(&content(&again), &content(&edited));
    assert_eq!(again.samples[0].transforms.len(), count);
    assert!(text.contains(
        "<transforms:biex transforms:length=\"256\"  transforms:maxRange=\"262144\"  transforms:neg=\"0\"  \
         transforms:width=\"-100\"  transforms:pos=\"4.5\" >"
    ));
    assert!(text.lines().all(|line| !line.trim().is_empty()));
    // A scale that was not touched is still the text that was in the file.
    let untouched = before.samples[0].transforms[2].span;
    assert!(text.contains(&WORKSPACE[untouched.start as usize..untouched.end as usize]));
}

#[test]
fn matrices_are_edited_applied_and_taken_off() {
    let before = original();
    assert_eq!(before.samples[0].matrix, Some(0));
    assert_eq!(before.samples[1].matrix, None);

    // An edited coefficient goes to the workspace's list and to the copy on
    // the sample.
    let mut edited = before.clone();
    edited.matrices[0]
        .matrix
        .set_value(0, 1, 0.125)
        .expect("the coefficient is set");
    let text = saved(&edited);
    let again = reread(&text);
    assert_same(&content(&again), &content(&edited));
    assert_eq!(again.matrices.len(), 1);
    assert_eq!(text.matches("transforms:value=\"0.125\"").count(), 2);

    // The matrix is applied to the second sample and taken off the first,
    // and a second matrix is added to the list.
    let mut edited = before.clone();
    edited.samples[1].matrix = Some(0);
    edited.samples[0].matrix = None;
    let mut other = before.matrices[0].matrix.clone();
    other.name = "Second".into();
    other.set_value(1, 0, 0.5).expect("the coefficient is set");
    edited.matrices.push(Matrix {
        matrix: other.clone(),
        id: None,
        listed: true,
        span: Span::default(),
    });
    let text = saved(&edited);
    let again = reread(&text);
    assert_eq!(
        again.matrix_of(&again.samples[1]),
        Some(&before.matrices[0].matrix)
    );
    assert_eq!(again.matrix_of(&again.samples[0]), None);
    assert_eq!(again.matrices.len(), 2);
    assert!(again.matrices.iter().all(|m| m.listed));
    assert_eq!(again.matrices[1].matrix, other);
    assert!(text.lines().all(|line| !line.trim().is_empty()));
}

#[test]
fn groups_are_edited_and_added() {
    let before = original();
    let mut edited = before.clone();
    let stained = edited
        .groups
        .iter()
        .position(|g| g.name == "Stained")
        .expect("the group");
    let group = &mut edited.groups[stained];
    group.sample_ids.push("2".into());
    group.manually_included.push("2".into());
    let PopulationKind::Gate(def) = &mut group.populations[0].kind else {
        panic!("the group's gate")
    };
    let GateShape::Rectangle { dimensions } = &mut def.shape else {
        panic!("a rectangle")
    };
    dimensions[0].max = Some(987.5);
    group
        .populations
        .push(population("Sub", Some(0), gate(polygon()), 0));
    group.populations[1].count = None;
    edited.groups.push(Group {
        name: "Made in FlowGo".into(),
        sample_ids: vec!["1".into()],
        populations: vec![PopulationNode {
            count: None,
            ..population("Whole", None, gate(ellipse()), 0)
        }],
        ..Group::default()
    });

    let text = saved(&edited);
    let again = reread(&text);
    assert_same(&content(&again), &content(&edited));
    assert!(text.contains("gating:max=\"987.5\""));
    assert!(text.contains("<GroupNode name=\"Made in FlowGo\"  annotation=\"\"  owningGroup=\"Made in FlowGo\"  expanded=\"1\"  sortPriority=\"10\"  count=\"-1\" >"));
    assert!(text.contains("<Population name=\"Sub\"  annotation=\"\"  owningGroup=\"\"  expanded=\"1\"  sortPriority=\"10\"  count=\"-1\" >"));
    // The untouched group is as it was.
    let all = before.groups[0].span;
    assert!(text.contains(&WORKSPACE[all.start as usize..all.end as usize]));
}

fn new_sample(id: &str) -> (Sample, Vec<(String, String)>) {
    let parameters: Vec<ParameterName> = ["FSC-A", "SSC-A", "FL1-A"]
        .iter()
        .map(|name| ParameterName {
            name: (*name).into(),
            label: "".into(),
        })
        .collect();
    let linear = Arc::new(TransformDef {
        element: "transforms:linear".into(),
        attributes: vec![
            ("transforms:minRange".into(), "0".into()),
            ("transforms:maxRange".into(), "1000".into()),
            ("gain".into(), "1".into()),
        ],
    });
    let mut sample = Sample {
        id: id.into(),
        name: format!("New {id}.fcs"),
        uri: format!("file:/C:/made%20up/New%20{id}.fcs"),
        parameters: parameters.clone().into(),
        file_parameter_count: 3,
        transforms: parameters
            .iter()
            .map(|p| AxisTransform {
                parameter: Arc::clone(&p.name),
                transform: Arc::clone(&linear),
                span: Span::default(),
            })
            .collect(),
        event_count: Some(1000),
        populations: vec![
            population("Cells", None, gate(polygon()), 800),
            population(
                "Bright",
                Some(0),
                gate(rectangle(&[("FL1-A", Some(100.0), None)])),
                200,
            ),
            population("Round", Some(0), gate(ellipse()), 300),
            population("Dim", Some(0), PopulationKind::Not(vec!["Bright".into()]), 600),
        ],
        statistics: vec![median("FSC-A", Some(432.1))],
        ..Sample::default()
    };
    sample.populations[1].statistics = vec![
        median("FL1-A", Some(250.5)),
        StatisticDef {
            name: "fj.stat.freqof".into(),
            ancestor: "Cells".into(),
            value: Some(25.0),
            ..StatisticDef::default()
        },
    ];
    let keywords = [
        ("$FIL", format!("New {id}.fcs")),
        ("$TOT", "1000".to_owned()),
        ("$PAR", "3".to_owned()),
        ("$P1N", "FSC-A".to_owned()),
        ("$P2N", "SSC-A".to_owned()),
        ("$P3N", "FL1-A".to_owned()),
        ("$CYT", "Made <up> & \"quoted\"".to_owned()),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    (sample, keywords)
}

#[test]
fn a_new_sample_is_added_with_its_keywords() {
    let before = original();
    let mut edited = before.clone();
    let (sample, keywords) = new_sample("3");
    edited.samples.push(sample);
    edited.groups[0].sample_ids.push("3".into());

    let mut out = Vec::new();
    let mut asked = Vec::new();
    let report = save(
        &mut Cursor::new(WORKSPACE.as_bytes()),
        &before,
        &edited,
        |sample| {
            asked.push(sample.id.clone());
            keywords.clone()
        },
        &mut out,
    )
    .expect("the workspace saves");
    assert!(report.notes.is_empty());
    assert_eq!(asked, ["3"]);
    let text = String::from_utf8(out).expect("UTF-8");
    let again = reread(&text);
    assert_same(&content(&again), &content(&edited));
    let added = &again.samples[2];
    assert_eq!(added.keyword_count, keywords.len());
    assert_eq!(added.identity.events, Some(1000));
    assert_eq!(
        added.identity.cytometer.as_deref(),
        Some("Made <up> & \"quoted\"")
    );
    assert_eq!(added.file_parameter_count, 3);
    let mut read_back = Vec::new();
    read_keywords(&mut Cursor::new(text.as_bytes()), added, |name, value| {
        read_back.push((name.to_owned(), value.to_owned()));
    })
    .expect("the keywords read");
    assert_eq!(read_back, keywords);
    // The samples that were there are as they were.
    for sample in &before.samples {
        assert!(text.contains(&WORKSPACE[sample.span.start as usize..sample.span.end as usize]));
    }
}

#[test]
fn a_workspace_made_in_flowgo_is_written_whole() {
    let mut workspace = Workspace::default();
    let matrix = SpilloverMatrix::compensation(
        "Made here",
        vec!["FL1-A".into(), "FSC-A".into()],
        vec![1.0, 0.25, 0.0625, 1.0],
    )
    .expect("a matrix");
    workspace.matrices.push(Matrix {
        matrix,
        id: None,
        listed: true,
        span: Span::default(),
    });
    let mut all_keywords = Vec::new();
    for id in ["1", "2"] {
        let (mut sample, keywords) = new_sample(id);
        if id == "2" {
            sample.matrix = Some(0);
        }
        workspace.samples.push(sample);
        all_keywords.push(keywords);
    }

    let mut out = Vec::new();
    write_new(
        &workspace,
        |sample| all_keywords[sample.id.parse::<usize>().expect("a number") - 1].clone(),
        &mut out,
    )
    .expect("the workspace is written");
    let text = String::from_utf8(out).expect("UTF-8");
    assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n <Workspace version=\"20.0\"  flowJoVersion=\"10.10.1\""));
    assert!(text.ends_with("\n   <weights/>\n </Workspace>\n"));

    let again = read(text.as_bytes()).expect("the written workspace reads");
    assert!(again.notes.is_empty(), "{:?}", again.notes);
    assert_eq!(again.flowjo_version(), Some("10.10.1"));
    assert_eq!(
        again.sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        [
            "WindowPosition",
            "TextTraits",
            "Columns",
            "Matrices",
            "Groups",
            "SampleList",
            "Exports",
            "SOPS",
            "experiment",
            "weights"
        ]
    );
    // FlowJo's group of every sample is made for a workspace without one.
    assert_eq!(again.groups.len(), 1);
    assert_eq!(again.groups[0].name, "All Samples");
    assert_eq!(again.groups[0].sample_ids, ["1", "2"]);
    let mut expected = workspace.clone();
    expected.groups = again.groups.clone();
    expected.attributes = again.attributes.clone();
    let mut wanted = content(&expected);
    wanted.retain(|line| !line.starts_with("section "));
    let mut got = content(&again);
    got.retain(|line| !line.starts_with("section "));
    assert_same(&got, &wanted);
    assert_eq!(
        again.matrix_of(&again.samples[1]),
        Some(&workspace.matrices[0].matrix)
    );

    // Gate ids are unique across the samples.
    let ids = gate_ids(&text);
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!((ids.len(), unique.len()), (6, 6));

    // What was written is in the style every element is written in, so a
    // later save over this file replaces only what is edited.
    let found = audit(&mut Cursor::new(text.as_bytes()), &again).expect("the audit reads");
    let different: Vec<&str> = found.different.iter().map(|d| d.what).collect();
    assert!(different.iter().all(|what| *what == "matrix"), "{different:?}");
    let mut edited = again.clone();
    edited.samples[0].populations[0].count = Some(801);
    let (list, _) = edits(&again, &edited, no_keywords);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].span, again.samples[0].populations[0].spans.open);
}

#[test]
fn a_workspace_read_from_a_file_is_written_whole_again() {
    let before = original();
    let mut out = Vec::new();
    write_new(
        &before,
        |sample| {
            let mut keywords = Vec::new();
            read_keywords(&mut Cursor::new(WORKSPACE.as_bytes()), sample, |name, value| {
                keywords.push((name.to_owned(), value.to_owned()));
            })
            .expect("the keywords read");
            keywords
        },
        &mut out,
    )
    .expect("the workspace is written");
    let text = String::from_utf8(out).expect("UTF-8");
    let again = read(text.as_bytes()).expect("the written workspace reads");
    // The gate FlowGo has no rule for cannot be written, so its population
    // comes back without one.
    let lost = |line: &String| line.starts_with("Cells/Curly ");
    let (mut wanted, mut got) = (content(&before), content(&again));
    assert_eq!(wanted.len(), got.len());
    wanted.retain(|line| !lost(line));
    got.retain(|line| !lost(line));
    assert_same(&got, &wanted);
    assert_eq!(
        again.samples.iter().map(|s| s.keyword_count).collect::<Vec<_>>(),
        before.samples.iter().map(|s| s.keyword_count).collect::<Vec<_>>()
    );
    assert_eq!(again.tables().len(), before.tables().len());
    assert_eq!(again.layouts().len(), before.layouts().len());
    assert_eq!(again.cytometers.len(), before.cytometers.len());
}

/// The layout editor of a workspace, to change.
fn editor(workspace: &mut Workspace) -> &mut XmlNode {
    workspace
        .sections
        .iter_mut()
        .find(|section| section.name == "LayoutEditor")
        .and_then(|section| section.node.as_mut())
        .expect("the workspace has a layout editor")
}

/// The first plot of the first layout, to change.
fn chart(workspace: &mut Workspace) -> &mut XmlNode {
    editor(workspace)
        .child_mut("Layout")
        .and_then(|layout| layout.child_mut("FigList"))
        .and_then(|figures| figures.child_mut("ChartData"))
        .expect("the layout has a plot")
}

/// The lines of `after` that `before` does not have at the same place.
/// Only for texts of as many lines.
fn changed_lines<'a>(before: &str, after: &'a str) -> Vec<&'a str> {
    assert_eq!(line_count(before), line_count(after));
    before
        .lines()
        .zip(after.lines())
        .filter(|(old, new)| old != new)
        .map(|(_, new)| new.trim())
        .collect()
}

#[test]
fn a_changed_plot_of_a_layout_is_written_where_it_differs() {
    let mut edited = original();
    let plot = chart(&mut edited);
    let mut now = ChartSpec::of(plot);
    assert_eq!(now.frame, [77.0, 26.0, 300.0, 250.0]);
    assert_eq!((now.x.as_str(), now.y.as_str()), ("FL1-A", ""));
    assert_eq!(now.layers.len(), 2);
    assert_eq!(now.layers[0].color, "#ff9933");
    now.frame = [100.0, 40.0, 300.0, 250.0];
    now.layers[0].color = "#112233".to_owned();
    update_chart(plot, &now, &[Some(0), Some(1)], &[0, 1]);

    let text = saved(&edited);
    // The plot's start tag and the layer's colour, and nothing else: the
    // rest of the plot is the text of the file, not FlowGo's writing of it.
    let changed = changed_lines(WORKSPACE, &text);
    assert_eq!(changed.len(), 2, "{changed:?}");
    assert!(changed[0].starts_with("<ChartData x=\"100\"  y=\"40\"  width=\"300\""));
    assert_eq!(changed[1], "<LegendSpec color=\"#112233\" />");
    assert!(text.contains("<![CDATA[kept <as is>]]>"));

    let mut again = reread(&text);
    assert_eq!(ChartSpec::of(chart(&mut again)), now);
    assert_same(&content(&again), &content(&original()));
}

/// The figures of the first layout, to change.
fn figures(workspace: &mut Workspace) -> &mut XmlNode {
    editor(workspace)
        .child_mut("Layout")
        .and_then(|layout| layout.child_mut("FigList"))
        .expect("the layout has figures")
}

#[test]
fn a_text_box_is_written_as_flowjo_escapes_it_and_changed_where_it_differs() {
    let mut ids = FigIds::at(1_800_000_000_000);
    let mut edited = original();
    let spec = TextSpec {
        frame: [400.0, 26.0, 164.0, 60.0],
        text: "Stained & unstained\n5 µm <beads>".to_owned(),
        size: 11.0,
        color: "#000000".to_owned(),
        border: Some("#000000".to_owned()),
    };
    figures(&mut edited).children.push(new_text(&spec, 10, &mut ids));
    let text = saved(&edited);
    // In the file the markup is escaped twice and the words three times,
    // which is how FlowJo wrote its own text box.
    assert!(text.contains(
        "<Content>    &amp;lt;p style=&amp;quot;margin-top:0;&amp;quot;&amp;gt;&amp;#xA;      &amp;lt;font face=&amp;quot;SansSerif&amp;quot; color=&amp;quot;#000000&amp;quot; style=&amp;quot;font-size:11pt;&amp;quot;&amp;gt;Stained &amp;amp;amp; unstained&amp;lt;/font&amp;gt;&amp;#xA;"
    ));
    assert!(text.contains("5 &amp;amp;#181;m &amp;amp;lt;beads&amp;amp;gt;&amp;lt;/font&amp;gt;"));
    assert!(
        text.contains("<StyledText x=\"400\"  y=\"26\"  width=\"164\"  height=\"60\"  lineWeight=\"Normal\"")
    );

    let first = reread(&text);
    let mut moved = reread(&text);
    let read = figures(&mut moved)
        .child_mut("StyledText")
        .expect("the text box is read back");
    assert_eq!(TextSpec::of(read), spec);
    assert_eq!(
        ChartSpec::of(chart(&mut moved)),
        ChartSpec::of(chart(&mut original()))
    );

    // A box that is moved is written with a new start tag, and its words
    // stay the bytes of the file.
    let mut now = spec.clone();
    now.frame = [410.0, 30.0, 164.0, 60.0];
    update_text(figures(&mut moved).child_mut("StyledText").unwrap(), &now);
    let mut out = Vec::new();
    save(
        &mut Cursor::new(text.as_bytes()),
        &first,
        &moved,
        no_keywords,
        &mut out,
    )
    .unwrap();
    let second = String::from_utf8(out).unwrap();
    let changed = changed_lines(&text, &second);
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(changed[0].starts_with("<StyledText x=\"410\"  y=\"30\"  width=\"164\""));
    let mut again = reread(&second);
    assert_eq!(
        TextSpec::of(figures(&mut again).child_mut("StyledText").unwrap()),
        now
    );
}

#[test]
fn layers_plots_and_layouts_are_added_and_removed() {
    let mut ids = FigIds::at(1_800_000_000_000);
    let mut edited = original();
    let plot = chart(&mut edited);
    let mut now = ChartSpec::of(plot);
    // The second layer goes, and a new one comes in front of the first.
    now.layers.remove(1);
    now.layers.insert(
        0,
        LayerSpec {
            sample_id: "2".to_owned(),
            path: String::new(),
            color: "#00aa00".to_owned(),
            text: "Unstained".to_owned(),
            control: true,
            member: 1,
        },
    );
    update_chart(plot, &now, &[None, Some(0)], &[0, 1]);

    // A second plot on the layout, and a second layout with a plot.
    let histogram = ChartSpec {
        frame: [40.0, 400.0, 200.0, 200.0],
        x: "FL2-A".to_owned(),
        y: String::new(),
        modal: true,
        legend: true,
        layers: now.layers.clone(),
    };
    let first = editor(&mut edited).child_mut("Layout").unwrap();
    first
        .child_mut("FigList")
        .unwrap()
        .children
        .push(new_chart(&histogram, 1, &mut ids));
    let mut second = new_layout("Dot plots", [612.0, 792.0], "All Samples");
    let dots = ChartSpec {
        y: "SSC-A".to_owned(),
        modal: false,
        ..histogram.clone()
    };
    second
        .child_mut("FigList")
        .unwrap()
        .children
        .push(new_chart(&dots, 0, &mut ids));
    editor(&mut edited).children.push(second);

    let text = saved(&edited);
    assert!(text.contains("<![CDATA[kept <as is>]]>"));
    // The layer that stayed is the line of the file.
    assert!(text.contains("            <DataLayer path=\"Cells/Low\"  sampleID=\"1\" >\n"));
    let again = reread(&text);
    let layouts = again.layouts();
    assert_eq!(layouts.len(), 2);
    assert_eq!(layouts[0].name(), "Layout");
    assert_eq!(layouts[1].name(), "Dot plots");
    let charts = layouts[0].charts();
    assert_eq!(charts.len(), 2);
    assert_eq!(ChartSpec::of(charts[0].node()), now);
    assert_eq!(ChartSpec::of(charts[1].node()), histogram);
    assert_eq!(ChartSpec::of(layouts[1].charts()[0].node()), dots);
    assert_same(&content(&again), &content(&original()));

    // Saving what was read back changes nothing more.
    let mut out = Vec::new();
    save(
        &mut Cursor::new(text.as_bytes()),
        &again,
        &again,
        no_keywords,
        &mut out,
    )
    .unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), text);

    // Taking the first layout away leaves the second as it was written.
    let mut fewer = again.clone();
    editor(&mut fewer).children.remove(0);
    let mut out = Vec::new();
    save(
        &mut Cursor::new(text.as_bytes()),
        &again,
        &fewer,
        no_keywords,
        &mut out,
    )
    .unwrap();
    let shorter = String::from_utf8(out).unwrap();
    let left = reread(&shorter);
    assert_eq!(left.layouts().len(), 1);
    let second = &text[text.find("<Layout name=\"Dot plots\"").unwrap()..text.rfind("</Layout>").unwrap()];
    assert!(shorter.contains(second));
    assert!(!shorter.contains("kept <as is>"));
    // No empty line is left where the layout was.
    let blank = |text: &str| text.lines().filter(|line| line.trim().is_empty()).count();
    assert_eq!(blank(&shorter), blank(&text));
    assert_eq!(shorter.matches("<Layout ").count(), 1);
}

#[test]
fn a_layout_editor_is_added_to_a_file_without_one() {
    let from = WORKSPACE.find("  <LayoutEditor").unwrap();
    let to = WORKSPACE.find("  <experiment/>").unwrap();
    let bare = format!("{}{}", &WORKSPACE[..from], &WORKSPACE[to..]);
    let before = read(bare.as_bytes()).unwrap();
    assert!(before.layouts().is_empty());

    let mut made = new_editor("Synthetic.wsp");
    made.children
        .insert(0, new_layout("Made here", [612.0, 792.0], "All Samples"));
    made.set("current", "Made here");
    let mut edited = before.clone();
    let after = edited
        .sections
        .iter()
        .position(|section| section.name == "TableEditor")
        .unwrap();
    edited.sections.insert(
        after + 1,
        Section {
            name: "LayoutEditor".to_owned(),
            span: Span::default(),
            node: Some(made),
        },
    );
    let mut out = Vec::new();
    let report = save(
        &mut Cursor::new(bare.as_bytes()),
        &before,
        &edited,
        no_keywords,
        &mut out,
    )
    .unwrap();
    assert!(report.notes.is_empty(), "{:?}", report.notes);
    let text = String::from_utf8(out).unwrap();
    let editor_at = text.find("<LayoutEditor").unwrap();
    assert!(text.find("</TableEditor>").unwrap() < editor_at);
    assert!(editor_at < text.find("<experiment/>").unwrap());
    let again = read(text.as_bytes()).unwrap();
    assert_eq!(again.layouts().len(), 1);
    assert_eq!(again.layouts()[0].name(), "Made here");
    assert_eq!(again.layouts()[0].group(), "All Samples");
    let mut wanted = content(&before);
    wanted.push("section LayoutEditor".to_owned());
    wanted.sort();
    let mut got = content(&again);
    got.sort();
    assert_same(&got, &wanted);
}

#[test]
fn a_workspace_made_in_flowgo_is_written_with_its_layouts() {
    let (sample, keywords) = new_sample("1");
    let spec = ChartSpec {
        frame: [72.0, 72.0, 216.0, 216.0],
        x: "FL1-A".to_owned(),
        y: String::new(),
        modal: true,
        legend: true,
        layers: vec![LayerSpec {
            sample_id: "1".to_owned(),
            path: String::new(),
            color: "#3b6fd4".to_owned(),
            ..LayerSpec::default()
        }],
    };
    let mut layout = new_layout("Overlays", [612.0, 792.0], "All Samples");
    layout.child_mut("FigList").unwrap().children.push(new_chart(
        &spec,
        0,
        &mut FigIds::at(1_800_000_000_000),
    ));
    let mut made = new_editor("Made.wsp");
    made.children.insert(0, layout);
    let workspace = Workspace {
        samples: vec![sample],
        sections: vec![Section {
            name: "LayoutEditor".to_owned(),
            span: Span::default(),
            node: Some(made),
        }],
        ..Workspace::default()
    };
    let mut out = Vec::new();
    write_new(&workspace, |_| keywords.clone(), &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    // After the samples and before the sections FlowJo ends a workspace
    // with, as in a file FlowJo wrote.
    let at = text.find("<LayoutEditor").unwrap();
    assert!(text.find("</SampleList>").unwrap() < at);
    assert!(at < text.find("<Exports").unwrap());
    assert_eq!(text.matches("<LayoutEditor").count(), 1);
    assert!(text.starts_with("<?xml"));
    assert!(text.contains("<WindowPosition"));

    let again = read(text.as_bytes()).unwrap();
    assert_eq!(again.samples.len(), 1);
    let layouts = again.layouts();
    assert_eq!(layouts.len(), 1);
    let charts = layouts[0].charts();
    assert_eq!(ChartSpec::of(charts[0].node()), spec);
    assert_eq!(layers_of(charts[0].node()).count(), 1);
    // FlowJo's default texts come back as they went out.
    let header = layouts[0].node().child("PageSection").unwrap();
    assert!(header.text.contains("<PageNumber/>"));
}

#[test]
fn a_model_that_is_not_of_the_file_is_an_error_not_a_panic() {
    let before = original();
    // Spans from another file reach past this one.
    let mut longer = String::from(WORKSPACE);
    longer.push_str(&" ".repeat(50_000));
    let mut strange = read(longer.replacen("count=\"4\"", "count=\"5\"", 1).as_bytes()).expect("reads");
    for sample in &mut strange.samples {
        for node in &mut sample.populations {
            node.span.start += 40_000;
            node.span.end += 40_000;
            node.name.push('!');
        }
    }
    for edited in [&strange, &Workspace::default()] {
        let mut out = Vec::new();
        let _ = save(
            &mut Cursor::new(WORKSPACE.as_bytes()),
            &before,
            edited,
            |_| Vec::new(),
            &mut out,
        );
        let mut out = Vec::new();
        let _ = save(
            &mut Cursor::new(WORKSPACE.as_bytes()),
            edited,
            &before,
            |_| Vec::new(),
            &mut out,
        );
    }
}

#[test]
fn edited_keywords_of_a_sample_in_the_file_replace_only_its_keywords() {
    let before = original();
    let mut edited = before.clone();
    edited.samples[0].keyword_edits = vec![
        ("$fil".to_owned(), "Renamed <well> & co.fcs".to_owned()),
        ("Treatment".to_owned(), "drug \"A\"".to_owned()),
    ];
    let text = saved(&edited);
    let after = reread(&text);
    let keywords = |workspace: &Workspace, source: &str, at: usize| {
        let mut found = Vec::new();
        read_keywords(
            &mut Cursor::new(source.as_bytes()),
            &workspace.samples[at],
            |name, value| {
                found.push((name.to_owned(), value.to_owned()));
            },
        )
        .expect("the keywords read");
        found
    };
    let mut wanted = keywords(&before, WORKSPACE, 0);
    let file = wanted
        .iter_mut()
        .find(|(name, _)| name == "$FIL")
        .expect("the file has $FIL");
    file.1 = "Renamed <well> & co.fcs".to_owned();
    wanted.push(("Treatment".to_owned(), "drug \"A\"".to_owned()));
    // Same order and names, the edit in place of the file's value, the new one last.
    assert_eq!(keywords(&after, &text, 0), wanted);
    assert_eq!(after.samples[0].keyword_count, wanted.len());
    // Everything else is as it was.
    assert_eq!(content(&after), content(&before));
    for sample in &before.samples[1..] {
        assert!(text.contains(&WORKSPACE[sample.span.start as usize..sample.span.end as usize]));
    }
    // Without edits nothing changes.
    let mut out = Vec::new();
    let (unchanged, _) = edits(&before, &before.clone(), no_keywords);
    assert!(unchanged.is_empty());
    save(
        &mut Cursor::new(WORKSPACE.as_bytes()),
        &before,
        &before.clone(),
        no_keywords,
        &mut out,
    )
    .expect("the workspace saves");
    assert_eq!(out, WORKSPACE.as_bytes());
}
