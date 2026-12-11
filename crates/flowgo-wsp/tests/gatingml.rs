//! Gating-ML 2.0: a tree written by FlowGo reads back to the same gates, and
//! documents written by hand by the specification read as expected.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use flowgo_comp::{Output, SpilloverMatrix};
use flowgo_gate::{AxisSettings, BiexSettings, LinearSettings, LogSettings, LogicleSettings};
use flowgo_wsp::gatingml::{self, GatingMl};
use flowgo_wsp::{
    AxisTransform, GateDef, GateDimension, GateShape, NodeSpans, PopulationKind, PopulationNode, Span,
    TransformDef,
};

fn axis(parameter: &str, settings: AxisSettings) -> AxisTransform {
    let wsp = settings.to_wsp();
    AxisTransform {
        parameter: Arc::from(parameter),
        transform: Arc::new(TransformDef {
            element: wsp.element.to_owned(),
            attributes: wsp
                .attributes
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
        }),
        span: Span::default(),
    }
}

fn gate(shape: GateShape) -> PopulationKind {
    PopulationKind::Gate(GateDef {
        id: None,
        parent_id: None,
        shape,
        events_inside: true,
        resolution: None,
        attributes: Vec::new(),
    })
}

fn node(name: &str, parent: Option<usize>, kind: PopulationKind) -> PopulationNode {
    PopulationNode {
        name: name.into(),
        parent,
        kind,
        count: None,
        attributes: Vec::new(),
        statistics: Vec::new(),
        span: Span::default(),
        spans: NodeSpans::default(),
    }
}

fn matrix() -> SpilloverMatrix {
    let mut m = SpilloverMatrix::new(
        "Panel 1",
        vec![Output::new("FL1-A"), Output::new("FL2-A")],
        vec!["FL1-A".into(), "FL2-A".into()],
        vec![1.0, 0.125, 0.03, 1.0],
    )
    .unwrap();
    m.prefix = "Comp-".into();
    m
}

const BIEX: BiexSettings = BiexSettings {
    pos: 4.42,
    neg: 0.0,
    width_basis: -100.0,
    max_range: 262144.0,
};

fn transforms() -> Vec<AxisTransform> {
    vec![
        axis(
            "FSC-A",
            AxisSettings::Linear(LinearSettings {
                min: -111.0,
                max: 262144.0,
                gain: 1.0,
            }),
        ),
        axis(
            "SSC-A",
            AxisSettings::Linear(LinearSettings {
                min: 0.0,
                max: 262144.0,
                gain: 1.0,
            }),
        ),
        axis("Comp-FL1-A", AxisSettings::Biex(BIEX)),
        axis(
            "Comp-FL2-A",
            AxisSettings::Log(LogSettings {
                offset: 1.0,
                decades: 5.0,
            }),
        ),
        axis(
            "FL3-A",
            AxisSettings::Logicle(LogicleSettings {
                t: 262144.0,
                w: 0.5,
                m: 4.5,
                a: 0.0,
            }),
        ),
    ]
}

fn tree() -> Vec<PopulationNode> {
    vec![
        node(
            "Cells",
            None,
            gate(GateShape::Polygon {
                x: "FSC-A".into(),
                y: "SSC-A".into(),
                vertices: vec![
                    [20000.0, 5000.0],
                    [200000.0, 8000.0],
                    [180000.0, 150000.0],
                    [30000.0, 100000.0],
                ],
            }),
        ),
        node(
            "FL1+ FL2-",
            Some(0),
            gate(GateShape::Rectangle {
                dimensions: vec![
                    GateDimension {
                        parameter: "Comp-FL1-A".into(),
                        min: Some(-50.0),
                        max: None,
                    },
                    GateDimension {
                        parameter: "Comp-FL2-A".into(),
                        min: None,
                        max: Some(1000.0),
                    },
                ],
            }),
        ),
        node(
            "FL1 bright",
            Some(0),
            gate(GateShape::Polygon {
                x: "Comp-FL1-A".into(),
                y: "Comp-FL2-A".into(),
                vertices: vec![
                    [1000.0, 10.0],
                    [100000.0, 10.0],
                    [100000.0, 50000.0],
                    [-20.0, 30000.0],
                ],
            }),
        ),
        node(
            "FL3 range",
            Some(0),
            gate(GateShape::Rectangle {
                dimensions: vec![GateDimension {
                    parameter: "FL3-A".into(),
                    min: Some(100.0),
                    max: Some(5000.0),
                }],
            }),
        ),
        node(
            "Blob",
            Some(0),
            gate(GateShape::Ellipse {
                x: "FL3-A".into(),
                y: "FSC-A".into(),
                foci: [[80.0, 100.0], [140.0, 130.0]],
                edge: Vec::new(),
                distance: 90.0,
            }),
        ),
        node(
            "Not bright",
            Some(0),
            PopulationKind::Not(vec!["Cells/FL1 bright".into()]),
        ),
        node(
            "Both",
            Some(0),
            PopulationKind::And(vec!["Cells/FL1 bright".into(), "Cells/FL3 range".into()]),
        ),
        node(
            "Bright child",
            Some(2),
            gate(GateShape::Rectangle {
                dimensions: vec![GateDimension {
                    parameter: "SSC-A".into(),
                    min: Some(0.0),
                    max: Some(9000.0),
                }],
            }),
        ),
    ]
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn shape(node: &PopulationNode) -> &GateShape {
    match &node.kind {
        PopulationKind::Gate(g) => &g.shape,
        other => panic!("{} is {other:?}", node.name),
    }
}

fn round_trip() -> (gatingml::Written, GatingMl) {
    let written = gatingml::write(&tree(), &transforms(), Some(&matrix()));
    let read = gatingml::read(written.xml.as_bytes()).unwrap();
    (written, read)
}

#[test]
fn every_population_is_written() {
    let (written, read) = round_trip();
    assert!(written.left_out.is_empty(), "{:?}", written.left_out);
    assert!(read.left_out.is_empty(), "{:?}", read.left_out);
    assert_eq!(written.notes.len(), 1, "the biex note: {:?}", written.notes);
    let names: Vec<_> = read
        .populations
        .iter()
        .map(|p| (p.name.as_str(), p.parent))
        .collect();
    let expected: Vec<_> = tree().iter().map(|p| (p.name.clone(), p.parent)).collect();
    let expected: Vec<_> = expected.iter().map(|(n, p)| (n.as_str(), *p)).collect();
    assert_eq!(names, expected);
}

#[test]
fn the_document_follows_the_standard() {
    let (written, _) = round_trip();
    let xml = &written.xml;
    assert!(xml.contains(r#"xmlns:gating="http://www.isac-net.org/std/Gating-ML/v2.0/gating""#));
    // Every scale is a transformation: linear as flin, biex as logicle.
    assert!(xml.contains(r#"<transforms:flin transforms:T="262144"  transforms:A="111" />"#));
    assert!(
        xml.contains(r#"<transforms:logicle transforms:T="262144"  transforms:W="1""#),
        "biex as logicle"
    );
    assert!(xml.contains(r#"<transforms:flog transforms:T="100000"  transforms:M="5" />"#));
    assert!(xml.contains(r#"gating:compensation-ref="Panel_1""#));
    assert!(xml.contains(r#"gating:compensation-ref="uncompensated""#));
    assert!(xml.contains(r#"<data-type:fcs-dimension data-type:name="FL1-A" />"#));
    assert_eq!(xml.matches("<transforms:transformation ").count(), 5);
    assert!(
        !xml.contains(r#"data-type:name="Comp-"#),
        "a compensated parameter is named by its matrix"
    );
}

#[test]
fn polygons_and_rectangles_read_back_in_data_units() {
    let (_, read) = round_trip();
    let original = tree();
    for (a, b) in original.iter().zip(&read.populations) {
        if !matches!(a.kind, PopulationKind::Gate(_)) {
            continue;
        }
        match (shape(a), shape(b)) {
            (
                GateShape::Polygon { x, y, vertices },
                GateShape::Polygon {
                    x: x2,
                    y: y2,
                    vertices: v2,
                },
            ) => {
                assert_eq!((x, y), (x2, y2));
                for (p, q) in vertices.iter().zip(v2) {
                    assert!(
                        close(p[0], q[0]) && close(p[1], q[1]),
                        "{}: {p:?} vs {q:?}",
                        a.name
                    );
                }
            }
            (GateShape::Rectangle { dimensions }, GateShape::Rectangle { dimensions: d2 }) => {
                assert_eq!(dimensions.len(), d2.len());
                for (p, q) in dimensions.iter().zip(d2) {
                    assert_eq!(p.parameter, q.parameter);
                    for (e, f) in [(p.min, q.min), (p.max, q.max)] {
                        match (e, f) {
                            (Some(e), Some(f)) => assert!(close(e, f), "{}: {e} vs {f}", a.name),
                            (None, None) => {}
                            other => panic!("{}: {other:?}", a.name),
                        }
                    }
                }
            }
            (
                GateShape::Ellipse { foci, distance, .. },
                GateShape::Ellipse {
                    foci: f2,
                    distance: d2,
                    edge,
                    ..
                },
            ) => {
                assert!(close(*distance, *d2), "{distance} vs {d2}");
                let same = |f: [[f64; 2]; 2], g: [[f64; 2]; 2]| {
                    (0..2).all(|i| (0..2).all(|j| (f[i][j] - g[i][j]).abs() < 1e-9))
                };
                assert!(
                    same(*foci, *f2) || same(*foci, [f2[1], f2[0]]),
                    "{foci:?} vs {f2:?}"
                );
                assert_eq!(edge.len(), 4);
            }
            _ => panic!("{} changed shape", a.name),
        }
    }
}

#[test]
fn boolean_populations_name_their_operands_by_path() {
    let (_, read) = round_trip();
    let find = |name: &str| read.populations.iter().find(|p| p.name == name).unwrap();
    assert_eq!(
        find("Not bright").kind,
        PopulationKind::Not(vec!["Cells/FL1 bright".into()])
    );
    assert_eq!(
        find("Both").kind,
        PopulationKind::And(vec!["Cells/FL1 bright".into(), "Cells/FL3 range".into()])
    );
}

#[test]
fn scales_and_matrix_read_back() {
    let (_, read) = round_trip();
    let kinds: Vec<_> = read
        .transforms
        .iter()
        .map(|t| (&*t.parameter, t.transform.kind()))
        .collect();
    assert!(kinds.contains(&("Comp-FL1-A", "logicle")), "{kinds:?}");
    assert!(kinds.contains(&("Comp-FL2-A", "log")), "{kinds:?}");
    assert!(kinds.contains(&("FL3-A", "logicle")), "{kinds:?}");
    assert!(kinds.contains(&("FSC-A", "linear")), "{kinds:?}");
    let fsc = read.transforms.iter().find(|t| &*t.parameter == "FSC-A").unwrap();
    assert_eq!(fsc.transform.number("minRange"), Some(-111.0));
    let log = read
        .transforms
        .iter()
        .find(|t| &*t.parameter == "Comp-FL2-A")
        .unwrap();
    assert!(close(log.transform.number("offset").unwrap(), 1.0));
    assert!(close(log.transform.number("decades").unwrap(), 5.0));
    let biex = read
        .transforms
        .iter()
        .find(|t| &*t.parameter == "Comp-FL1-A")
        .unwrap();
    let back = LogicleSettings {
        t: biex.transform.number("T").unwrap(),
        w: biex.transform.number("W").unwrap(),
        m: biex.transform.number("M").unwrap(),
        a: biex.transform.number("A").unwrap(),
    };
    assert_eq!(back.as_flowjo_biex(), BIEX, "the logicle is the biex's own");

    let [m] = read.matrices.as_slice() else {
        panic!("{:?}", read.matrices)
    };
    let original = matrix();
    assert_eq!(m.name, original.name);
    assert_eq!(m.prefix, "Comp-");
    assert_eq!(m.detectors(), original.detectors());
    assert_eq!(m.values(), original.values());
}

#[test]
fn what_gatingml_cannot_say_is_left_out_with_its_children() {
    let mut populations = tree();
    if let PopulationKind::Gate(g) = &mut populations[2].kind {
        g.events_inside = false;
    }
    let written = gatingml::write(&populations, &transforms(), Some(&matrix()));
    let left: Vec<_> = written.left_out.iter().map(|l| l.what.as_str()).collect();
    // FL1 bright, the two booleans that use it, and its child.
    assert_eq!(left.len(), 4, "{:?}", written.left_out);
    for name in ["FL1 bright", "Not bright", "Both", "Bright child"] {
        assert!(left.contains(&name), "{name} in {left:?}");
    }
    let read = gatingml::read(written.xml.as_bytes()).unwrap();
    assert_eq!(read.populations.len(), 4);
    assert!(read.left_out.is_empty());
}

#[test]
fn without_a_matrix_comp_parameters_use_the_fcs_files_own() {
    let written = gatingml::write(&tree(), &transforms(), None);
    assert!(written.xml.contains(r#"gating:compensation-ref="FCS""#));
    assert!(!written.xml.contains("spectrumMatrix"));
    let read = gatingml::read(written.xml.as_bytes()).unwrap();
    assert!(read.transforms.iter().any(|t| &*t.parameter == "Comp-FL1-A"));
}

/// A document in the form of the Gating-ML 2.0 specification's examples,
/// with transformations FlowGo does not write itself, a quadrant gate and
/// gates FlowGo cannot read.
const HAND_WRITTEN: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gating:Gating-ML
    xmlns:gating="http://www.isac-net.org/std/Gating-ML/v2.0/gating"
    xmlns:transforms="http://www.isac-net.org/std/Gating-ML/v2.0/transformations"
    xmlns:data-type="http://www.isac-net.org/std/Gating-ML/v2.0/datatypes">
  <transforms:transformation transforms:id="Lin">
    <transforms:flin transforms:T="1000" transforms:A="0" />
  </transforms:transformation>
  <transforms:transformation transforms:id="Log">
    <transforms:flog transforms:T="10000" transforms:M="4" />
  </transforms:transformation>
  <transforms:transformation transforms:id="Ratio">
    <transforms:fratio transforms:A="1" transforms:B="0" transforms:C="0">
      <data-type:fcs-dimension data-type:name="FL1" />
      <data-type:fcs-dimension data-type:name="FL2" />
    </transforms:fratio>
  </transforms:transformation>
  <gating:RectangleGate gating:id="Range1">
    <gating:dimension gating:min="0.25" gating:max="0.75" gating:transformation-ref="Lin" gating:compensation-ref="uncompensated">
      <data-type:fcs-dimension data-type:name="FSC" />
    </gating:dimension>
  </gating:RectangleGate>
  <gating:QuadrantGate gating:id="Quad" gating:parent_id="Range1">
    <gating:divider gating:id="A" gating:compensation-ref="FCS" gating:transformation-ref="Log">
      <data-type:fcs-dimension data-type:name="FL1" />
      <gating:value>0.5</gating:value>
    </gating:divider>
    <gating:divider gating:id="B" gating:compensation-ref="uncompensated">
      <data-type:fcs-dimension data-type:name="SSC" />
      <gating:value>300</gating:value>
    </gating:divider>
    <gating:Quadrant gating:id="LowLow">
      <gating:position gating:divider_ref="A" gating:location="0.1" />
      <gating:position gating:divider_ref="B" gating:location="10" />
    </gating:Quadrant>
    <gating:Quadrant gating:id="HighHigh">
      <gating:position gating:divider_ref="A" gating:location="0.9" />
      <gating:position gating:divider_ref="B" gating:location="1000" />
    </gating:Quadrant>
  </gating:QuadrantGate>
  <gating:RectangleGate gating:id="UnderHigh" gating:parent_id="HighHigh">
    <gating:dimension gating:min="1" gating:compensation-ref="uncompensated">
      <data-type:fcs-dimension data-type:name="FL4" />
    </gating:dimension>
  </gating:RectangleGate>
  <gating:BooleanGate gating:id="Either">
    <gating:or>
      <gating:gateReference gating:ref="LowLow" />
      <gating:gateReference gating:ref="HighHigh" />
    </gating:or>
  </gating:BooleanGate>
  <gating:BooleanGate gating:id="Complement">
    <gating:and>
      <gating:gateReference gating:ref="LowLow" gating:use-as-complement="true" />
      <gating:gateReference gating:ref="HighHigh" />
    </gating:and>
  </gating:BooleanGate>
  <gating:RectangleGate gating:id="OnRatio">
    <gating:dimension gating:min="0.1" gating:compensation-ref="uncompensated">
      <data-type:new-dimension data-type:transformation-ref="Ratio" />
    </gating:dimension>
  </gating:RectangleGate>
  <gating:RectangleGate gating:id="Orphan" gating:parent_id="Nowhere">
    <gating:dimension gating:min="1" gating:compensation-ref="uncompensated">
      <data-type:fcs-dimension data-type:name="FL4" />
    </gating:dimension>
  </gating:RectangleGate>
  <gating:RectangleGate gating:id="OrphanChild" gating:parent_id="Orphan">
    <gating:dimension gating:min="1" gating:compensation-ref="uncompensated">
      <data-type:fcs-dimension data-type:name="FL4" />
    </gating:dimension>
  </gating:RectangleGate>
</gating:Gating-ML>
"#;

#[test]
fn a_hand_written_document_reads_as_the_standard_says() {
    let read = gatingml::read(HAND_WRITTEN.as_bytes()).unwrap();
    let names: Vec<_> = read.populations.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Range1", "LowLow", "HighHigh", "UnderHigh", "Either"]);
    let find = |name: &str| read.populations.iter().find(|p| p.name == name).unwrap();

    // flin: value = position * (T + A) - A.
    let GateShape::Rectangle { dimensions } = shape(find("Range1")) else {
        panic!()
    };
    assert_eq!(dimensions[0].parameter, "FSC");
    assert!(close(dimensions[0].min.unwrap(), 250.0) && close(dimensions[0].max.unwrap(), 750.0));

    // flog: value = T * 10^(M * (position - 1)); 0.5 on T=10^4, M=4 is 100.
    let GateShape::Rectangle { dimensions } = shape(find("LowLow")) else {
        panic!()
    };
    assert_eq!(dimensions[0].parameter, "Comp-FL1");
    assert_eq!(dimensions[0].min, None);
    assert!(close(dimensions[0].max.unwrap(), 100.0));
    assert_eq!((dimensions[1].min, dimensions[1].max), (None, Some(300.0)));
    let GateShape::Rectangle { dimensions } = shape(find("HighHigh")) else {
        panic!()
    };
    assert!(close(dimensions[0].min.unwrap(), 100.0));
    assert_eq!((dimensions[1].min, dimensions[1].max), (Some(300.0), None));
    assert_eq!(find("LowLow").parent, Some(0));
    assert_eq!(find("UnderHigh").parent, Some(2));
    assert_eq!(
        find("Either").kind,
        PopulationKind::Or(vec!["Range1/LowLow".into(), "Range1/HighHigh".into()])
    );

    let left: Vec<_> = read.left_out.iter().map(|l| l.what.as_str()).collect();
    for id in ["Complement", "OnRatio", "Orphan", "OrphanChild"] {
        assert!(left.contains(&id), "{id} in {:?}", read.left_out);
    }
    assert_eq!(left.len(), 4, "{:?}", read.left_out);

    let kinds: Vec<_> = read
        .transforms
        .iter()
        .map(|t| (&*t.parameter, t.transform.kind()))
        .collect();
    assert_eq!(kinds, [("FSC", "linear"), ("Comp-FL1", "log")]);
}

#[test]
fn a_document_that_is_not_gatingml_is_refused() {
    assert!(gatingml::read(&b"<Workspace></Workspace>"[..]).is_err());
    assert!(gatingml::read(&b"<gating:Gating-ML>"[..]).is_err());
    assert!(gatingml::read(&b"not xml"[..]).is_err());
}

/// With `FLOWGO_GATINGML_OUT=<file>`, writes the round-trip document there
/// for the independent check in `tools/reference/gatingml/`.
#[test]
fn writes_the_document_for_the_reference_check() {
    if let Some(path) = std::env::var_os("FLOWGO_GATINGML_OUT") {
        let written = gatingml::write(&tree(), &transforms(), Some(&matrix()));
        std::fs::write(path, written.xml).unwrap();
    }
}
