//! Gating-ML 2.0, the ISAC standard for gates, scales and compensation, so
//! that a gating tree can go to and come from other analysis programs.
//!
//! [`write()`] turns one sample's gating tree, its axis scales and its matrix
//! into a Gating-ML 2.0 document; [`read()`] turns a Gating-ML 2.0 document
//! back into the same types. Both work on the workspace model of this crate,
//! with parameters by name, so a gating tree read from a FlowJo workspace
//! can be written as Gating-ML and a Gating-ML file can be saved for FlowJo.
//!
//! # How FlowJo's gates become Gating-ML gates
//!
//! FlowJo draws a gate on the axis scales of its plot, so a polygon's edges
//! are straight on those scales, and writes the vertices in data units.
//! Gating-ML expresses the same thing with a `transformation-ref` on each
//! dimension, the coordinates then being positions on the transformed axis.
//! So on a non-linear axis FlowGo writes the axis's scale as a Gating-ML
//! transformation and each coordinate as its position on that scale, and a
//! Gating-ML reader that follows the standard selects the same region.
//!
//! * A parameter with no scale has no transformation, and its coordinates
//!   are data values.
//! * `linear` is Gating-ML's `flin` with `T = maxRange` and `A = -minRange`.
//! * `log`, `fasinh`, `logicle` and `hyperlog` are Gating-ML's `flog`,
//!   `fasinh`, `logicle` and `hyperlog`.
//! * FlowJo's biexponential scale has no Gating-ML form. It is a Logicle
//!   with `T = maxRange`, `M = pos`, `A = neg` and `W = log10(-width) / 2`
//!   (see [`LogicleSettings::as_flowjo_biex`]), tabulated by FlowJo, so it
//!   is written as that `logicle`. FlowJo's table and the exact Logicle
//!   differ by about one part in a thousand, so an event right on an edge
//!   can land on the other side.
//! * An ellipse, which FlowJo stores in its 256 by 256 display grid, is
//!   written as Gating-ML's mean, covariance matrix and distance.
//! * Quadrants, which FlowJo stores as rectangles with open ends, are
//!   written as rectangle gates. A Gating-ML quadrant gate is read as one
//!   rectangle per quadrant.
//! * NOT, AND and OR populations are boolean gates.
//!
//! Gating-ML has no population names, only ids, so each gate's id is made
//! from its name and the name itself is kept in `data-type:custom_info`,
//! where other programs ignore it. Gates FlowGo cannot express (a gate
//! selecting the events outside its outline, a shape it has no rule for)
//! are left out of the document and listed in the result.
//!
//! # Compensation
//!
//! A dimension names its matrix: `uncompensated`, `FCS` (the matrix in the
//! FCS file) or the id of a `spectrumMatrix` in the document. FlowGo writes
//! the sample's matrix, when given, as a `spectrumMatrix` and refers to it
//! from every parameter the matrix computes (`Comp-FL1-A` becomes `FL1-A`
//! with the matrix's id). Without a matrix, a parameter named `Comp-...` is
//! referred to the FCS file's matrix. Reading reverses this: a parameter of a
//! matrix is named with the matrix's prefix, `Comp-` unless the document's
//! custom information says otherwise.
//!
//! # Not yet checked
//!
//! No Gating-ML file from FlowJo or from Mase's instruments has been seen.
//! The element and attribute names follow the Gating-ML 2.0 specification
//! and its XML schemas; the tests check the arithmetic and that a document
//! FlowGo writes reads back to the same gates.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;

use flowgo_comp::{Output, SpilloverMatrix};
use flowgo_gate::{
    ArcsinhSettings, AxisSettings, BiexSettings, HyperlogSettings, LinearSettings, LogSettings,
    LogicleSettings, Scale,
};

use crate::error::WspError;
use crate::model::{
    AxisTransform, GateDef, GateDimension, GateShape, NodeSpans, PopulationKind, PopulationNode, Span,
    TransformDef, XmlNode, parse_number,
};
use crate::read::ReadOptions;
use crate::write::{end, line, number, tag};
use crate::xml::{self, Kind, XmlReader};

/// The namespace of Gating-ML 2.0 gates.
pub const GATING_NS: &str = "http://www.isac-net.org/std/Gating-ML/v2.0/gating";
/// The namespace of Gating-ML 2.0 transformations and matrices.
pub const TRANSFORMS_NS: &str = "http://www.isac-net.org/std/Gating-ML/v2.0/transformations";
/// The namespace of Gating-ML 2.0 data types.
pub const DATATYPE_NS: &str = "http://www.isac-net.org/std/Gating-ML/v2.0/datatypes";

/// The prefix FlowJo gives the parameters a matrix computes.
const DEFAULT_PREFIX: &str = "Comp-";
/// The grid FlowJo evaluates a gate on when the gate does not say.
const DEFAULT_RESOLUTION: u32 = 256;
/// The element of FlowGo's own information inside `custom_info`.
const FLOWGO: &str = "flowgo";

/// Something that could not be carried across, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// The population's name when writing, the gate's id when reading.
    pub what: String,
    /// Why, in a sentence.
    pub why: String,
}

/// A Gating-ML document written by [`write()`].
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    /// The document, UTF-8 XML.
    pub xml: String,
    /// The populations that are not in it.
    pub left_out: Vec<LeftOut>,
    /// Things a reader should know, such as a biexponential axis written as
    /// a Logicle.
    pub notes: Vec<String>,
}

/// A Gating-ML document read by [`read()`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GatingMl {
    /// The gating tree, parents before children, with parameters by name and
    /// vertices in data units as in a FlowJo workspace.
    pub populations: Vec<PopulationNode>,
    /// The scale of each parameter that a gate gives a transformation, one
    /// per parameter, as FlowJo would write it.
    pub transforms: Vec<AxisTransform>,
    /// The document's `spectrumMatrix` and `spilloverMatrix` elements.
    pub matrices: Vec<SpilloverMatrix>,
    /// The gates that could not be read.
    pub left_out: Vec<LeftOut>,
    /// Things a caller should know, such as a parameter that two gates give
    /// different scales.
    pub notes: Vec<String>,
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// How one parameter's data values become coordinates in the document.
#[derive(Debug, Clone)]
enum Axis {
    /// No scale, so no transformation: coordinates are data values.
    Data,
    /// A transformation: coordinates are positions on `scale`.
    Transformed { id: String, scale: Scale },
}

impl Axis {
    fn coordinate(&self, value: f64) -> f64 {
        match self {
            Axis::Data => value,
            Axis::Transformed { scale, .. } => scale.position(value),
        }
    }

    /// `coordinate = offset + factor * position`, for display positions.
    fn position_map(&self) -> Option<(f64, f64)> {
        match self {
            Axis::Data => None,
            Axis::Transformed { .. } => Some((0.0, 1.0)),
        }
    }
}

/// A Gating-ML transformation: its element's local name, its numbers and
/// the scale that computes its positions.
type Transformation = (&'static str, Vec<(&'static str, f64)>, Scale);

/// The foci, distance sum and edge points of an ellipse.
type Ellipse = ([[f64; 2]; 2], f64, Vec<[f64; 2]>);

/// The Gating-ML form of a FlowJo scale: the transformation element with its
/// attributes, and the scale that computes its positions.
fn gatingml_transform(settings: &AxisSettings) -> Result<Transformation, String> {
    let build = |s: AxisSettings| s.scale().map_err(|e| e.to_string());
    Ok(match *settings {
        AxisSettings::Linear(LinearSettings { min, max, .. }) => {
            ("flin", vec![("T", max), ("A", -min)], build(*settings)?)
        }
        AxisSettings::Log(LogSettings { offset, decades }) => {
            let t = offset * 10f64.powf(decades);
            ("flog", vec![("T", t), ("M", decades)], build(*settings)?)
        }
        AxisSettings::Arcsinh(ArcsinhSettings { t, m, a }) => {
            ("fasinh", vec![("T", t), ("M", m), ("A", a)], build(*settings)?)
        }
        AxisSettings::Logicle(LogicleSettings { t, w, m, a }) => (
            "logicle",
            vec![("T", t), ("W", w), ("M", m), ("A", a)],
            build(*settings)?,
        ),
        AxisSettings::Hyperlog(HyperlogSettings { t, w, m, a }) => (
            "hyperlog",
            vec![("T", t), ("W", w), ("M", m), ("A", a)],
            build(*settings)?,
        ),
        AxisSettings::Biex(biex) => {
            let logicle = biex_as_logicle(biex);
            let LogicleSettings { t, w, m, a } = logicle;
            (
                "logicle",
                vec![("T", t), ("W", w), ("M", m), ("A", a)],
                build(AxisSettings::Logicle(logicle))?,
            )
        }
        _ => return Err("the scale has no Gating-ML form".into()),
    })
}

/// The Logicle that FlowJo's biexponential scale tabulates.
pub fn biex_as_logicle(biex: BiexSettings) -> LogicleSettings {
    LogicleSettings {
        t: biex.max_range,
        w: (-biex.width_basis).log10() / 2.0,
        m: biex.pos,
        a: biex.neg,
    }
}

/// An id Gating-ML accepts (an XML name without a colon), made from `name`
/// and unique among `used`.
fn make_id(name: &str, fallback: &str, used: &mut HashSet<String>) -> String {
    let mut id: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let starts_well = id.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_');
    if id.is_empty() {
        id = fallback.to_owned();
    } else if !starts_well {
        id.insert(0, '_');
    }
    let mut candidate = id.clone();
    let mut n = 2;
    while !used.insert(candidate.clone()) {
        candidate = format!("{id}_{n}");
        n += 1;
    }
    candidate
}

fn ns_attrs() -> [(&'static str, &'static str); 4] {
    [
        ("xmlns:gating", GATING_NS),
        ("xmlns:transforms", TRANSFORMS_NS),
        ("xmlns:data-type", DATATYPE_NS),
        ("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance"),
    ]
}

fn fcs_dimension(out: &mut String, depth: usize, name: &str) {
    line(out, depth);
    tag(out, "data-type:fcs-dimension", &[("data-type:name", name)], true);
}

fn value_element(out: &mut String, depth: usize, name: &str, value: f64) {
    line(out, depth);
    tag(out, name, &[("data-type:value", number(value))], true);
}

fn custom_info(out: &mut String, depth: usize, attributes: &[(&str, String)]) {
    line(out, depth);
    tag::<&str, &str>(out, "data-type:custom_info", &[], false);
    line(out, depth + 1);
    tag(out, FLOWGO, attributes, true);
    line(out, depth);
    end(out, "data-type:custom_info");
}

/// The matrix, as Gating-ML's `spectrumMatrix`: one row per computed
/// parameter (a fluorochrome), one column per detector.
fn spectrum_matrix(out: &mut String, depth: usize, id: &str, matrix: &SpilloverMatrix) {
    line(out, depth);
    tag(
        out,
        "transforms:spectrumMatrix",
        &[
            ("transforms:id", id),
            ("transforms:matrix-inverted-already", "false"),
        ],
        false,
    );
    custom_info(
        out,
        depth + 1,
        &[
            ("name", matrix.name.clone()),
            ("prefix", matrix.prefix.clone()),
            ("suffix", matrix.suffix.clone()),
        ],
    );
    line(out, depth + 1);
    tag::<&str, &str>(out, "transforms:fluorochromes", &[], false);
    for output in matrix.outputs() {
        fcs_dimension(out, depth + 2, &output.detector);
    }
    line(out, depth + 1);
    end(out, "transforms:fluorochromes");
    line(out, depth + 1);
    tag::<&str, &str>(out, "transforms:detectors", &[], false);
    for detector in matrix.detectors() {
        fcs_dimension(out, depth + 2, detector);
    }
    line(out, depth + 1);
    end(out, "transforms:detectors");
    let width = matrix.detectors().len();
    for row in matrix.values().chunks(width.max(1)) {
        line(out, depth + 1);
        tag::<&str, &str>(out, "transforms:spectrum", &[], false);
        for &value in row {
            line(out, depth + 2);
            tag(
                out,
                "transforms:coefficient",
                &[("transforms:value", number(value))],
                true,
            );
        }
        line(out, depth + 1);
        end(out, "transforms:spectrum");
    }
    line(out, depth);
    end(out, "transforms:spectrumMatrix");
}

/// The matrix and the name a dimension has in the document.
fn compensation<'a>(parameter: &'a str, matrix: Option<(&str, &SpilloverMatrix)>) -> (String, &'a str) {
    if let Some((id, m)) = matrix {
        let inner = parameter
            .strip_prefix(m.prefix.as_str())
            .and_then(|rest| rest.strip_suffix(m.suffix.as_str()));
        if let Some(inner) = inner.filter(|inner| m.outputs().iter().any(|o| o.detector == *inner)) {
            return (id.to_owned(), inner);
        }
        return ("uncompensated".into(), parameter);
    }
    match parameter.strip_prefix(DEFAULT_PREFIX) {
        Some(inner) if !inner.is_empty() => ("FCS".into(), inner),
        _ => ("uncompensated".into(), parameter),
    }
}

/// Writes a gating tree as a Gating-ML 2.0 document.
///
/// `populations` is a sample's tree as in [`Sample::populations`](crate::Sample),
/// `transforms` its axis scales, and `matrix` the matrix its compensated
/// parameters come from, if any. Populations that cannot be written are
/// listed in [`Written::left_out`]; their children are left out with them.
pub fn write(
    populations: &[PopulationNode],
    transforms: &[AxisTransform],
    matrix: Option<&SpilloverMatrix>,
) -> Written {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    tag(&mut out, "gating:Gating-ML", &ns_attrs(), false);
    let mut left_out = Vec::new();
    let mut notes = Vec::new();
    let mut ids = HashSet::new();

    let matrix_id = matrix.map(|m| make_id(&m.name, "Matrix", &mut ids));
    if let (Some(id), Some(m)) = (&matrix_id, matrix) {
        spectrum_matrix(&mut out, 1, id, m);
    }
    let matrix = matrix_id.as_deref().zip(matrix);

    // One transformation per distinct scale, written on first use.
    let mut axes: HashMap<String, Axis> = HashMap::new();
    let mut written_scales: Vec<(Arc<TransformDef>, String)> = Vec::new();
    let mut transform_xml = String::new();
    let mut axis_of = |parameter: &str,
                       notes: &mut Vec<String>,
                       ids: &mut HashSet<String>|
     -> Result<Axis, String> {
        if let Some(axis) = axes.get(parameter) {
            return Ok(axis.clone());
        }
        let Some(found) = transforms.iter().find(|t| &*t.parameter == parameter) else {
            let axis = Axis::Data;
            axes.insert(parameter.to_owned(), axis.clone());
            return Ok(axis);
        };
        let def = &found.transform;
        let attributes: Vec<(&str, &str)> = def
            .attributes
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let settings = AxisSettings::from_wsp(&def.element, &attributes)
            .map_err(|e| format!("the scale of {parameter}: {e}"))?;
        let (kind, numbers, scale) =
            gatingml_transform(&settings).map_err(|e| format!("the scale of {parameter}: {e}"))?;
        let axis = {
            if matches!(settings, AxisSettings::Biex(_)) {
                notes.push(format!(
                        "{parameter}: FlowJo's biexponential scale is written as the Logicle it tabulates; the two differ by about one part in a thousand"
                    ));
            }
            let id = match written_scales.iter().find(|(d, _)| d == def) {
                Some((_, id)) => id.clone(),
                None => {
                    let id = make_id(&format!("T_{parameter}"), "T", ids);
                    line(&mut transform_xml, 1);
                    tag(
                        &mut transform_xml,
                        "transforms:transformation",
                        &[("transforms:id", id.as_str())],
                        false,
                    );
                    let attrs: Vec<(String, String)> = numbers
                        .iter()
                        .map(|(k, v)| (format!("transforms:{k}"), number(*v)))
                        .collect();
                    line(&mut transform_xml, 2);
                    tag(&mut transform_xml, &format!("transforms:{kind}"), &attrs, true);
                    line(&mut transform_xml, 1);
                    end(&mut transform_xml, "transforms:transformation");
                    written_scales.push((Arc::clone(def), id.clone()));
                    id
                }
            };
            Axis::Transformed { id, scale }
        };
        axes.insert(parameter.to_owned(), axis.clone());
        Ok(axis)
    };

    // Ids first, so that boolean gates can refer to any population.
    let mut gate_ids: Vec<Option<String>> = Vec::with_capacity(populations.len());
    for (index, node) in populations.iter().enumerate() {
        let parent_ok = node
            .parent
            .is_none_or(|p| p < index && gate_ids.get(p).is_some_and(Option::is_some));
        let why = if !parent_ok {
            Some("its parent is not in the document".to_owned())
        } else {
            match &node.kind {
                PopulationKind::Gate(gate) if !gate.events_inside => {
                    Some("it selects the events outside its gate, which Gating-ML cannot say".into())
                }
                PopulationKind::Gate(GateDef {
                    shape: GateShape::Other { element },
                    ..
                }) => Some(format!("FlowGo has no rule for its {element} gate")),
                PopulationKind::Other(what) => Some(what.clone()),
                _ => None,
            }
        };
        match why {
            Some(why) => {
                left_out.push(LeftOut {
                    what: node.name.clone(),
                    why,
                });
                gate_ids.push(None);
            }
            None => gate_ids.push(Some(make_id(&node.name, "Gate", &mut ids))),
        }
    }
    let paths: Vec<String> = (0..populations.len())
        .map(|i| crate::model::path(populations, i).join("/"))
        .collect();

    let mut gate_xml: Vec<Option<String>> = vec![None; populations.len()];
    for (index, node) in populations.iter().enumerate() {
        let Some(id) = gate_ids[index].clone() else {
            continue;
        };
        // A parent comes first, so a parent that failed is already known.
        if node.parent.is_some_and(|p| gate_ids[p].is_none()) {
            left_out.push(LeftOut {
                what: node.name.clone(),
                why: "its parent is not in the document".into(),
            });
            gate_ids[index] = None;
            continue;
        }
        let parent = node.parent.and_then(|p| gate_ids[p].clone());
        let mut xml = String::new();
        let result = write_gate(
            &mut xml,
            node,
            &id,
            parent.as_deref(),
            populations,
            &paths,
            &gate_ids,
            matrix,
            &mut |p| axis_of(p, &mut notes, &mut ids),
        );
        match result {
            Ok(()) => gate_xml[index] = Some(xml),
            Err(why) => {
                left_out.push(LeftOut {
                    what: node.name.clone(),
                    why,
                });
                gate_ids[index] = None;
            }
        }
    }
    // A boolean gate whose operand failed refers to nothing, and a child of
    // a population that is not written has no parent. Repeat until settled.
    let mut changed = true;
    while changed {
        changed = false;
        for (index, node) in populations.iter().enumerate() {
            if gate_xml[index].is_none() {
                continue;
            }
            if node.parent.is_some_and(|p| gate_xml[p].is_none()) {
                left_out.push(LeftOut {
                    what: node.name.clone(),
                    why: "its parent is not in the document".into(),
                });
                gate_xml[index] = None;
                changed = true;
                continue;
            }
            if let PopulationKind::Not(names) | PopulationKind::And(names) | PopulationKind::Or(names) =
                &node.kind
            {
                let missing = names.iter().find(|name| {
                    resolve(name, node.parent, populations, &paths).is_none_or(|t| gate_xml[t].is_none())
                });
                if let Some(name) = missing {
                    left_out.push(LeftOut {
                        what: node.name.clone(),
                        why: format!("it refers to {name}, which is not in the document"),
                    });
                    gate_xml[index] = None;
                    changed = true;
                }
            }
        }
    }
    out.push_str(&transform_xml);
    for xml in gate_xml.into_iter().flatten() {
        out.push_str(&xml);
    }
    out.push('\n');
    end(&mut out, "gating:Gating-ML");
    out.push('\n');
    Written {
        xml: out,
        left_out,
        notes,
    }
}

#[allow(clippy::too_many_arguments)]
fn write_gate(
    out: &mut String,
    node: &PopulationNode,
    id: &str,
    parent: Option<&str>,
    populations: &[PopulationNode],
    paths: &[String],
    gate_ids: &[Option<String>],
    matrix: Option<(&str, &SpilloverMatrix)>,
    axis_of: &mut dyn FnMut(&str) -> Result<Axis, String>,
) -> Result<(), String> {
    let mut body = String::new();
    let mut gate_attrs: Vec<(&str, String)> = vec![("gating:id", id.to_owned())];
    if let Some(parent) = parent {
        gate_attrs.push(("gating:parent_id", parent.to_owned()));
    }
    let info = [("name", node.name.clone())];
    let element;
    let dimension = |body: &mut String, parameter: &str, axis: &Axis, ends: Option<[Option<f64>; 2]>| {
        let (comp, name) = compensation(parameter, matrix);
        let mut attrs: Vec<(&str, String)> = vec![("gating:compensation-ref", comp)];
        if let Axis::Transformed { id, .. } = axis {
            attrs.push(("gating:transformation-ref", id.clone()));
        }
        if let Some([min, max]) = ends {
            if let Some(min) = min {
                attrs.push(("gating:min", number(axis.coordinate(min))));
            }
            if let Some(max) = max {
                attrs.push(("gating:max", number(axis.coordinate(max))));
            }
        }
        line(body, 2);
        tag(body, "gating:dimension", &attrs, false);
        fcs_dimension(body, 3, name);
        line(body, 2);
        end(body, "gating:dimension");
    };
    match &node.kind {
        PopulationKind::Gate(gate) => match &gate.shape {
            GateShape::Polygon { x, y, vertices } => {
                if vertices.len() < 3 {
                    return Err(format!("its polygon has {} vertices", vertices.len()));
                }
                element = "gating:PolygonGate";
                let (ax, ay) = (axis_of(x)?, axis_of(y)?);
                dimension(&mut body, x, &ax, None);
                dimension(&mut body, y, &ay, None);
                for &[vx, vy] in vertices {
                    line(&mut body, 2);
                    tag::<&str, &str>(&mut body, "gating:vertex", &[], false);
                    value_element(&mut body, 3, "gating:coordinate", ax.coordinate(vx));
                    value_element(&mut body, 3, "gating:coordinate", ay.coordinate(vy));
                    line(&mut body, 2);
                    end(&mut body, "gating:vertex");
                }
            }
            GateShape::Rectangle { dimensions } => {
                if dimensions.is_empty() {
                    return Err("its rectangle has no dimensions".into());
                }
                element = "gating:RectangleGate";
                for d in dimensions {
                    let axis = axis_of(&d.parameter)?;
                    dimension(&mut body, &d.parameter, &axis, Some([d.min, d.max]));
                }
            }
            GateShape::Ellipse {
                x, y, foci, distance, ..
            } => {
                element = "gating:EllipsoidGate";
                let (ax, ay) = (axis_of(x)?, axis_of(y)?);
                let (Some((ox, fx)), Some((oy, fy))) = (ax.position_map(), ay.position_map()) else {
                    return Err("its ellipse is on an axis with no scale".into());
                };
                let resolution = f64::from(gate.resolution.unwrap_or(DEFAULT_RESOLUTION));
                let (centre, cov) = ellipse_to_covariance(*foci, *distance)?;
                // Grid units to document coordinates: c = o + f * g / resolution.
                let (sx, sy) = (fx / resolution, fy / resolution);
                let mean = [ox + sx * centre[0], oy + sy * centre[1]];
                let cov = [
                    [cov[0][0] * sx * sx, cov[0][1] * sx * sy],
                    [cov[1][0] * sx * sy, cov[1][1] * sy * sy],
                ];
                dimension(&mut body, x, &ax, None);
                dimension(&mut body, y, &ay, None);
                line(&mut body, 2);
                tag::<&str, &str>(&mut body, "gating:mean", &[], false);
                value_element(&mut body, 3, "gating:coordinate", mean[0]);
                value_element(&mut body, 3, "gating:coordinate", mean[1]);
                line(&mut body, 2);
                end(&mut body, "gating:mean");
                line(&mut body, 2);
                tag::<&str, &str>(&mut body, "gating:covarianceMatrix", &[], false);
                for row in cov {
                    line(&mut body, 3);
                    tag::<&str, &str>(&mut body, "gating:row", &[], false);
                    value_element(&mut body, 4, "gating:entry", row[0]);
                    value_element(&mut body, 4, "gating:entry", row[1]);
                    line(&mut body, 3);
                    end(&mut body, "gating:row");
                }
                line(&mut body, 2);
                end(&mut body, "gating:covarianceMatrix");
                value_element(&mut body, 2, "gating:distanceSquare", 1.0);
            }
            GateShape::Other { element } => return Err(format!("FlowGo has no rule for its {element} gate")),
        },
        PopulationKind::Not(names) | PopulationKind::And(names) | PopulationKind::Or(names) => {
            element = "gating:BooleanGate";
            let operator = match &node.kind {
                PopulationKind::Not(_) => "gating:not",
                PopulationKind::And(_) => "gating:and",
                _ => "gating:or",
            };
            let wanted = if matches!(node.kind, PopulationKind::Not(_)) {
                1
            } else {
                2
            };
            if names.len() < wanted || (wanted == 1 && names.len() != 1) {
                return Err(format!("its {} has {} operands", &operator[7..], names.len()));
            }
            line(&mut body, 2);
            tag::<&str, &str>(&mut body, operator, &[], false);
            for name in names {
                let target = resolve(name, node.parent, populations, paths)
                    .ok_or_else(|| format!("it refers to {name}, which is not in the tree"))?;
                let target_id = gate_ids
                    .get(target)
                    .cloned()
                    .flatten()
                    .ok_or_else(|| format!("it refers to {name}, which is not in the document"))?;
                line(&mut body, 3);
                tag(
                    &mut body,
                    "gating:gateReference",
                    &[("gating:ref", target_id)],
                    true,
                );
            }
            line(&mut body, 2);
            end(&mut body, operator);
        }
        PopulationKind::Other(what) => return Err(what.clone()),
    }
    line(out, 1);
    tag(out, element, &gate_attrs, false);
    custom_info(out, 2, &info);
    out.push_str(&body);
    line(out, 1);
    end(out, element);
    Ok(())
}

/// The population a NOT, AND or OR names: by its path from the sample, or
/// failing that by name, a sibling first.
fn resolve(
    name: &str,
    parent: Option<usize>,
    populations: &[PopulationNode],
    paths: &[String],
) -> Option<usize> {
    paths
        .iter()
        .position(|p| p == name)
        .or_else(|| {
            populations
                .iter()
                .position(|p| p.parent == parent && p.name == name)
        })
        .or_else(|| populations.iter().position(|p| p.name == name))
}

/// The centre and covariance matrix (distance squared 1) of the ellipse
/// whose points have distances to the two foci that add up to `distance`.
fn ellipse_to_covariance(foci: [[f64; 2]; 2], distance: f64) -> Result<([f64; 2], [[f64; 2]; 2]), String> {
    let [[x1, y1], [x2, y2]] = foci;
    let centre = [(x1 + x2) / 2.0, (y1 + y2) / 2.0];
    let a = distance / 2.0;
    let c = ((x2 - x1).hypot(y2 - y1)) / 2.0;
    if !(a.is_finite() && a > c && c.is_finite()) {
        return Err("its ellipse's distance is not longer than the gap between its foci".into());
    }
    let b2 = a * a - c * c;
    let angle = (y2 - y1).atan2(x2 - x1);
    let (s, co) = angle.sin_cos();
    let a2 = a * a;
    let cov = [
        [a2 * co * co + b2 * s * s, (a2 - b2) * s * co],
        [(a2 - b2) * s * co, a2 * s * s + b2 * co * co],
    ];
    Ok((centre, cov))
}

/// The foci and distance sum of the ellipse `(p - mean)' cov^-1 (p - mean) <= d2`.
fn covariance_to_ellipse(mean: [f64; 2], cov: [[f64; 2]; 2], d2: f64) -> Result<Ellipse, String> {
    let (p, q, r) = (cov[0][0], (cov[0][1] + cov[1][0]) / 2.0, cov[1][1]);
    let half_trace = (p + r) / 2.0;
    let gap = (((p - r) / 2.0).powi(2) + q * q).sqrt();
    let (l1, l2) = (half_trace + gap, half_trace - gap);
    if !(d2 > 0.0 && l2 > 0.0 && l1.is_finite()) {
        return Err("its covariance matrix is not positive definite".into());
    }
    // The major axis's direction.
    let angle = if gap == 0.0 {
        0.0
    } else {
        0.5 * (2.0 * q).atan2(p - r)
    };
    let (s, c) = angle.sin_cos();
    let (a, b) = ((l1 * d2).sqrt(), (l2 * d2).sqrt());
    let f = (a * a - b * b).sqrt();
    let foci = [
        [mean[0] - f * c, mean[1] - f * s],
        [mean[0] + f * c, mean[1] + f * s],
    ];
    let edge = vec![
        [mean[0] - a * c, mean[1] - a * s],
        [mean[0] + a * c, mean[1] + a * s],
        [mean[0] - b * s, mean[1] + b * c],
        [mean[0] + b * s, mean[1] - b * c],
    ];
    Ok((foci, 2.0 * a, edge))
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Reads a whole document into a tree of elements.
fn parse<R: Read>(source: R) -> Result<XmlNode, WspError> {
    let mut reader = XmlReader::new(source, ReadOptions::default().max_token_bytes);
    let mut stack: Vec<XmlNode> = Vec::new();
    while let Some(token) = reader.next()? {
        match token.kind {
            Kind::Start => {
                let name = token.name()?.to_owned();
                let mut attributes = Vec::new();
                for attr in token.attrs() {
                    let (key, value) = attr?;
                    let key = std::str::from_utf8(key).map_err(|_| {
                        WspError::xml(token.span.start, "an attribute name that is not UTF-8")
                    })?;
                    attributes.push((
                        key.to_owned(),
                        xml::decode(value, true, token.span.start)?.into_owned(),
                    ));
                }
                stack.push(XmlNode {
                    name,
                    attributes,
                    ..XmlNode::default()
                });
            }
            Kind::End => {
                let Some(done) = stack.pop() else {
                    return Err(WspError::xml(token.span.start, "an end tag with nothing open"));
                };
                match stack.last_mut() {
                    Some(parent) => parent.children.push(done),
                    None => return Ok(done),
                }
            }
            Kind::Text | Kind::CData => {
                let text = token.text()?;
                if let Some(top) = stack.last_mut().filter(|_| !text.trim().is_empty()) {
                    top.text.push_str(&text);
                }
            }
            Kind::Other => {}
        }
    }
    Err(WspError::NotAWorkspace(
        "the document ends before its root element does".into(),
    ))
}

/// What a dimension of a gate refers to.
struct Dim {
    parameter: String,
    transform: Option<String>,
    min: Option<f64>,
    max: Option<f64>,
}

/// The `custom_info` FlowGo wrote, if any.
fn flowgo_info(node: &XmlNode) -> Option<&XmlNode> {
    node.child("custom_info").and_then(|info| info.child(FLOWGO))
}

fn attr_number(node: &XmlNode, name: &str) -> Option<f64> {
    node.attr(name).and_then(parse_number)
}

/// A coordinate's value: a `data-type:value` attribute, or the text.
fn value_of(node: &XmlNode) -> Option<f64> {
    attr_number(node, "value").or_else(|| parse_number(&node.text))
}

/// Reads a Gating-ML 2.0 document.
///
/// Fails only when the document is not XML or not Gating-ML. A gate that
/// cannot be read is listed in [`GatingMl::left_out`] with its children.
pub fn read<R: Read>(source: R) -> Result<GatingMl, WspError> {
    let root = parse(source)?;
    if root.local_name() != "Gating-ML" {
        return Err(WspError::NotAWorkspace(format!(
            "the root element is {}, not Gating-ML",
            root.local_name()
        )));
    }
    let mut result = GatingMl::default();

    // Matrices: id -> (prefix, suffix).
    let mut matrices: HashMap<String, (String, String)> = HashMap::new();
    for node in &root.children {
        let kind = node.local_name();
        if kind != "spectrumMatrix" && kind != "spilloverMatrix" {
            continue;
        }
        let id = node.attr("id").unwrap_or_default().to_owned();
        match read_matrix(node, &id) {
            Ok(matrix) => {
                matrices.insert(id, (matrix.prefix.clone(), matrix.suffix.clone()));
                result.matrices.push(matrix);
            }
            Err(why) => result.left_out.push(LeftOut { what: id, why }),
        }
    }

    // Transformations: id -> settings.
    let mut scales: HashMap<String, Result<(AxisSettings, Scale), String>> = HashMap::new();
    for node in root.children_named("transformation") {
        let id = node.attr("id").unwrap_or_default().to_owned();
        scales.insert(id, read_transformation(node));
    }

    let name_of = |dimension: &XmlNode| -> Result<(String, Option<String>), String> {
        let fcs = dimension
            .child("fcs-dimension")
            .and_then(|f| f.attr("name"))
            .ok_or("a dimension names no FCS parameter (ratio dimensions are not supported)")?;
        let parameter = match dimension.attr("compensation-ref").unwrap_or("uncompensated") {
            "uncompensated" => fcs.to_owned(),
            "FCS" => format!("{DEFAULT_PREFIX}{fcs}"),
            id => match matrices.get(id) {
                Some((prefix, suffix)) => format!("{prefix}{fcs}{suffix}"),
                None => {
                    return Err(format!(
                        "a dimension refers to the matrix {id}, which is not in the document"
                    ));
                }
            },
        };
        Ok((parameter, dimension.attr("transformation-ref").map(str::to_owned)))
    };
    let dims_of = |gate: &XmlNode, element: &str| -> Result<Vec<Dim>, String> {
        gate.children_named(element)
            .map(|d| {
                let (parameter, transform) = name_of(d)?;
                Ok(Dim {
                    parameter,
                    transform,
                    min: attr_number(d, "min"),
                    max: attr_number(d, "max"),
                })
            })
            .collect()
    };

    // The scale each parameter gets, first gate first.
    let mut chosen: HashMap<String, String> = HashMap::new();
    let mut chosen_order: Vec<String> = Vec::new();
    let mut notes = Vec::new();
    let mut to_value = |dim: &Dim, coordinate: f64| -> Result<f64, String> {
        let Some(id) = &dim.transform else {
            return Ok(coordinate);
        };
        let (_, scale) = scales
            .get(id)
            .ok_or_else(|| format!("it refers to the transformation {id}, which is not in the document"))?
            .as_ref()
            .map_err(|why| format!("its transformation {id}: {why}"))?;
        match chosen.get(&dim.parameter) {
            None => {
                chosen.insert(dim.parameter.clone(), id.clone());
                chosen_order.push(dim.parameter.clone());
            }
            Some(other) if other != id => {
                let note = format!(
                    "{} is gated on more than one scale; FlowGo keeps {other}",
                    dim.parameter
                );
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            _ => {}
        }
        Ok(scale.value_at(coordinate))
    };
    // coordinate = offset + factor * position, on an axis with a transformation.
    let position_of = |dim: &Dim| dim.transform.as_ref().map(|_| (0.0, 1.0));

    // Gates, by id, in document order. A quadrant gate gives one gate per
    // quadrant.
    struct Pending {
        id: String,
        parent: Option<String>,
        name: String,
        kind: Result<PopulationKind, String>,
        refs: Vec<String>,
    }
    let mut pending: Vec<Pending> = Vec::new();
    for gate in &root.children {
        let element = gate.local_name();
        if !element.ends_with("Gate") {
            continue;
        }
        let id = gate.attr("id").unwrap_or_default().to_owned();
        let parent = gate.attr("parent_id").map(str::to_owned);
        let name = flowgo_info(gate)
            .and_then(|i| i.attr("name"))
            .unwrap_or(&id)
            .to_owned();
        let inside = |shape: GateShape| {
            PopulationKind::Gate(GateDef {
                id: None,
                parent_id: None,
                shape,
                events_inside: true,
                resolution: None,
                attributes: Vec::new(),
            })
        };
        let mut refs = Vec::new();
        let kind: Result<PopulationKind, String> = (|| match element {
            "RectangleGate" => {
                let dims = dims_of(gate, "dimension")?;
                if dims.is_empty() {
                    return Err("the rectangle has no dimensions".into());
                }
                let dimensions = dims
                    .iter()
                    .map(|d| {
                        Ok(GateDimension {
                            parameter: d.parameter.clone(),
                            min: d.min.map(|v| to_value(d, v)).transpose()?,
                            max: d.max.map(|v| to_value(d, v)).transpose()?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(inside(GateShape::Rectangle { dimensions }))
            }
            "PolygonGate" => {
                let dims = dims_of(gate, "dimension")?;
                let [dx, dy] = dims.as_slice() else {
                    return Err(format!("the polygon has {} dimensions, not 2", dims.len()));
                };
                let vertices = gate
                    .children_named("vertex")
                    .map(|v| {
                        let mut c = v.children_named("coordinate").map(value_of);
                        match (c.next().flatten(), c.next().flatten()) {
                            (Some(x), Some(y)) => Ok([to_value(dx, x)?, to_value(dy, y)?]),
                            _ => Err("a vertex lacks a coordinate".to_owned()),
                        }
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                if vertices.len() < 3 {
                    return Err(format!("the polygon has {} vertices", vertices.len()));
                }
                Ok(inside(GateShape::Polygon {
                    x: dx.parameter.clone(),
                    y: dy.parameter.clone(),
                    vertices,
                }))
            }
            "EllipsoidGate" => {
                let dims = dims_of(gate, "dimension")?;
                let [dx, dy] = dims.as_slice() else {
                    return Err(format!(
                        "the ellipsoid has {} dimensions; FlowGo draws ellipses on 2",
                        dims.len()
                    ));
                };
                let numbers = |node: Option<&XmlNode>, name: &str| -> Vec<f64> {
                    node.into_iter()
                        .flat_map(|n| n.children_named(name))
                        .filter_map(value_of)
                        .collect()
                };
                let mean = numbers(gate.child("mean"), "coordinate");
                let rows: Vec<Vec<f64>> = gate
                    .child("covarianceMatrix")
                    .into_iter()
                    .flat_map(|m| m.children_named("row"))
                    .map(|r| numbers(Some(r), "entry"))
                    .collect();
                let d2 = gate
                    .child("distanceSquare")
                    .and_then(value_of)
                    .ok_or("the ellipse has no distanceSquare")?;
                let ([mx, my], [[a, b], [c, d]]) = (
                    <[f64; 2]>::try_from(mean.as_slice())
                        .map_err(|_| "the ellipse's mean is not 2 numbers")?,
                    match rows.as_slice() {
                        [r0, r1] => [
                            <[f64; 2]>::try_from(r0.as_slice())
                                .map_err(|_| "a covariance row is not 2 numbers")?,
                            <[f64; 2]>::try_from(r1.as_slice())
                                .map_err(|_| "a covariance row is not 2 numbers")?,
                        ],
                        _ => return Err("the covariance matrix is not 2 by 2".into()),
                    },
                );
                let (Some((ox, fx)), Some((oy, fy))) = (position_of(dx), position_of(dy)) else {
                    return Err("the ellipse is on an axis with no transformation, so FlowGo cannot place it on a plot".into());
                };
                // Touch the scales so that the parameters get them.
                to_value(dx, mx)?;
                to_value(dy, my)?;
                let res = f64::from(DEFAULT_RESOLUTION);
                let (sx, sy) = (res / fx, res / fy);
                let mean = [(mx - ox) * sx, (my - oy) * sy];
                let cov = [[a * sx * sx, b * sx * sy], [c * sx * sy, d * sy * sy]];
                let (foci, distance, edge) = covariance_to_ellipse(mean, cov, d2)?;
                Ok(inside(GateShape::Ellipse {
                    x: dx.parameter.clone(),
                    y: dy.parameter.clone(),
                    foci,
                    edge,
                    distance,
                }))
            }
            "BooleanGate" => {
                let (op, operands) = ["and", "or", "not"]
                    .iter()
                    .find_map(|op| gate.child(op).map(|n| (*op, n)))
                    .ok_or("the boolean gate has no and, or or not")?;
                for r in operands.children_named("gateReference") {
                    if r.attr("use-as-complement") == Some("true") {
                        return Err(
                            "an operand is used as its complement, which FlowGo has no rule for".into(),
                        );
                    }
                    refs.push(r.attr("ref").ok_or("a gate reference has no ref")?.to_owned());
                }
                match (op, refs.len()) {
                    ("not", 1) => Ok(PopulationKind::Not(Vec::new())),
                    ("not", n) => Err(format!("the not has {n} operands")),
                    (_, n) if n < 2 => Err(format!("the {op} has {n} operand")),
                    ("and", _) => Ok(PopulationKind::And(Vec::new())),
                    _ => Ok(PopulationKind::Or(Vec::new())),
                }
            }
            "QuadrantGate" => Err("quadrant".into()),
            other => Err(format!("FlowGo has no rule for a {other}")),
        })();
        if element == "QuadrantGate" {
            match read_quadrants(gate, &dims_of, &mut to_value) {
                Ok(quadrants) => {
                    for (qid, dimensions) in quadrants {
                        pending.push(Pending {
                            name: qid.clone(),
                            id: qid,
                            parent: parent.clone(),
                            kind: Ok(inside(GateShape::Rectangle { dimensions })),
                            refs: Vec::new(),
                        });
                    }
                }
                Err(why) => result.left_out.push(LeftOut { what: id, why }),
            }
            continue;
        }
        pending.push(Pending {
            id,
            parent,
            name,
            kind,
            refs,
        });
    }

    // Order parents before children and give each its place.
    let by_id: HashMap<&str, usize> = pending
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect();
    let mut place: Vec<Option<usize>> = vec![None; pending.len()];
    let mut failed: Vec<bool> = pending.iter().map(|p| p.kind.is_err()).collect();
    for (i, p) in pending.iter().enumerate() {
        if let Err(why) = &p.kind {
            result.left_out.push(LeftOut {
                what: p.id.clone(),
                why: why.clone(),
            });
        } else if p
            .parent
            .as_deref()
            .is_some_and(|parent| !by_id.contains_key(parent))
        {
            failed[i] = true;
            result.left_out.push(LeftOut {
                what: p.id.clone(),
                why: "its parent is not in the document".into(),
            });
        }
    }
    let mut progress = true;
    while progress {
        progress = false;
        for (i, p) in pending.iter().enumerate() {
            if place[i].is_some() || failed[i] {
                continue;
            }
            let parent = match p.parent.as_deref().map(|id| by_id[id]) {
                None => None,
                Some(j) if failed[j] => {
                    failed[i] = true;
                    progress = true;
                    result.left_out.push(LeftOut {
                        what: p.id.clone(),
                        why: "its parent could not be read".into(),
                    });
                    continue;
                }
                Some(j) => match place[j] {
                    Some(at) => Some(at),
                    None => continue,
                },
            };
            let Ok(kind) = &p.kind else { continue };
            place[i] = Some(result.populations.len());
            result.populations.push(PopulationNode {
                name: p.name.clone(),
                parent,
                kind: kind.clone(),
                count: None,
                attributes: Vec::new(),
                statistics: Vec::new(),
                span: Span::default(),
                spans: NodeSpans::default(),
            });
            progress = true;
        }
    }
    for (i, p) in pending.iter().enumerate() {
        if place[i].is_none() && !failed[i] {
            result.left_out.push(LeftOut {
                what: p.id.clone(),
                why: "its parents form a loop".into(),
            });
        }
    }
    // Boolean operands, as paths from the sample.
    let mut dropped = Vec::new();
    for (i, p) in pending.iter().enumerate() {
        let Some(at) = place[i] else { continue };
        if p.refs.is_empty() {
            continue;
        }
        let mut names = Vec::new();
        for r in &p.refs {
            match by_id.get(r.as_str()).and_then(|&j| place[j]) {
                Some(target) => names.push(crate::model::path(&result.populations, target).join("/")),
                None => {
                    dropped.push((
                        at,
                        LeftOut {
                            what: p.id.clone(),
                            why: format!("it refers to {r}, which could not be read"),
                        },
                    ));
                    break;
                }
            }
        }
        if let PopulationKind::Not(list) | PopulationKind::And(list) | PopulationKind::Or(list) =
            &mut result.populations[at].kind
        {
            *list = names;
        }
    }
    for (at, why) in dropped {
        result.populations[at].kind = PopulationKind::Other(why.why.clone());
        result.left_out.push(why);
    }

    for parameter in chosen_order {
        let id = &chosen[&parameter];
        if let Some(Ok((settings, _))) = scales.get(id) {
            let wsp = settings.to_wsp();
            result.transforms.push(AxisTransform {
                parameter: Arc::from(parameter.as_str()),
                transform: Arc::new(TransformDef {
                    element: wsp.element.to_owned(),
                    attributes: wsp
                        .attributes
                        .into_iter()
                        .map(|(k, v)| (k.to_owned(), v))
                        .collect(),
                }),
                span: Span::default(),
            });
        }
    }
    result.notes = notes;
    Ok(result)
}

type DimsOf<'a> = dyn Fn(&XmlNode, &str) -> Result<Vec<Dim>, String> + 'a;

/// The quadrants of a quadrant gate, each as rectangle dimensions.
fn read_quadrants(
    gate: &XmlNode,
    dims_of: &DimsOf<'_>,
    to_value: &mut dyn FnMut(&Dim, f64) -> Result<f64, String>,
) -> Result<Vec<(String, Vec<GateDimension>)>, String> {
    let dims = dims_of(gate, "divider")?;
    let mut dividers: HashMap<String, (usize, Vec<f64>)> = HashMap::new();
    for (i, divider) in gate.children_named("divider").enumerate() {
        let mut values: Vec<f64> = divider.children_named("value").filter_map(value_of).collect();
        values.sort_by(f64::total_cmp);
        if values.is_empty() {
            return Err("a divider has no value".into());
        }
        dividers.insert(divider.attr("id").unwrap_or_default().to_owned(), (i, values));
    }
    gate.children_named("Quadrant")
        .map(|q| {
            let id = q.attr("id").unwrap_or_default().to_owned();
            let mut dimensions = Vec::new();
            for position in q.children_named("position") {
                let divider = position.attr("divider_ref").unwrap_or_default();
                let (index, values) = dividers.get(divider).ok_or_else(|| {
                    format!("quadrant {id} refers to the divider {divider}, which is not there")
                })?;
                let location =
                    attr_number(position, "location").ok_or("a quadrant position has no location")?;
                let below = values.iter().rev().find(|&&v| v <= location).copied();
                let above = values.iter().find(|&&v| v > location).copied();
                let dim = &dims[*index];
                dimensions.push(GateDimension {
                    parameter: dim.parameter.clone(),
                    min: below.map(|v| to_value(dim, v)).transpose()?,
                    max: above.map(|v| to_value(dim, v)).transpose()?,
                });
            }
            Ok((id, dimensions))
        })
        .collect()
}

fn read_transformation(node: &XmlNode) -> Result<(AxisSettings, Scale), String> {
    let inner = node
        .children
        .iter()
        .find(|c| c.local_name() != "custom_info")
        .ok_or("the transformation is empty")?;
    let n = |name: &str| {
        attr_number(inner, name).ok_or_else(|| format!("its {} has no {name}", inner.local_name()))
    };
    let settings = match inner.local_name() {
        "flin" => {
            let (t, a) = (n("T")?, n("A")?);
            AxisSettings::Linear(LinearSettings {
                min: -a,
                max: t,
                gain: 1.0,
            })
        }
        "flog" => {
            let (t, m) = (n("T")?, n("M")?);
            AxisSettings::Log(LogSettings {
                offset: t / 10f64.powf(m),
                decades: m,
            })
        }
        "fasinh" => AxisSettings::Arcsinh(ArcsinhSettings {
            t: n("T")?,
            m: n("M")?,
            a: n("A")?,
        }),
        "logicle" => AxisSettings::Logicle(LogicleSettings {
            t: n("T")?,
            w: n("W")?,
            m: n("M")?,
            a: n("A")?,
        }),
        "hyperlog" => AxisSettings::Hyperlog(HyperlogSettings {
            t: n("T")?,
            w: n("W")?,
            m: n("M")?,
            a: n("A")?,
        }),
        other => return Err(format!("FlowGo has no rule for the {other} transformation")),
    };
    let scale = settings.scale().map_err(|e| e.to_string())?;
    Ok((settings, scale))
}

fn read_matrix(node: &XmlNode, id: &str) -> Result<SpilloverMatrix, String> {
    let names = |list: &str| -> Vec<String> {
        node.child(list)
            .into_iter()
            .flat_map(|l| l.children_named("fcs-dimension"))
            .filter_map(|d| d.attr("name").map(str::to_owned))
            .collect()
    };
    let (rows, columns, row_element) = if node.local_name() == "spectrumMatrix" {
        (names("fluorochromes"), names("detectors"), "spectrum")
    } else {
        // Gating-ML's spilloverMatrix lists the parameters once and gives one
        // row of coefficients per parameter.
        let all = names("fluorochromes");
        let spill = if all.is_empty() { names("parameters") } else { all };
        (spill.clone(), spill, "spillover")
    };
    let mut values = Vec::new();
    for row in node.children_named(row_element) {
        values.extend(
            row.children_named("coefficient")
                .filter_map(|c| attr_number(c, "value").or_else(|| parse_number(&c.text))),
        );
    }
    if node.attr("matrix-inverted-already") == Some("true") {
        return Err("the matrix is already inverted, which FlowGo has no rule for".into());
    }
    if values.len() != rows.len() * columns.len() {
        return Err(format!(
            "the matrix has {} coefficients for {} by {}",
            values.len(),
            rows.len(),
            columns.len()
        ));
    }
    let info = flowgo_info(node);
    let name = info.and_then(|i| i.attr("name")).unwrap_or(id).to_owned();
    let mut matrix = SpilloverMatrix::new(name, rows.into_iter().map(Output::new).collect(), columns, values)
        .map_err(|e| e.to_string())?;
    matrix.prefix = info
        .and_then(|i| i.attr("prefix"))
        .unwrap_or(DEFAULT_PREFIX)
        .to_owned();
    matrix.suffix = info.and_then(|i| i.attr("suffix")).unwrap_or_default().to_owned();
    Ok(matrix)
}
