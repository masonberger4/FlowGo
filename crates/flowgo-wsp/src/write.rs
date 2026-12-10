//! FlowJo's XML, written the way FlowJo 10.10 writes it.
//!
//! FlowJo puts one tag on a line, indents by two spaces from a first column
//! of one, separates attributes with two spaces and ends a tag that has
//! attributes with a space. Numbers are the shortest decimal that reads
//! back the same, never with an exponent. Written this way, an element FlowGo did not change comes out
//! byte for byte as FlowJo wrote it, which is how the tests check that
//! nothing the model holds is lost.

use std::collections::HashSet;

use crate::model::{
    AxisTransform, Criterion, GateDef, GateShape, Group, PopulationKind, PopulationNode, Sample,
    StatisticDef, XmlNode, local,
};

/// Starts a new line at `depth` elements below the document.
pub(crate) fn line(out: &mut String, depth: usize) {
    out.push('\n');
    out.extend(std::iter::repeat_n(' ', 1 + 2 * depth));
}

/// Writes text as the content of an attribute or an element.
pub(crate) fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push(c),
            c if c.is_control() => {
                out.push_str("&#");
                out.push_str(&u32::from(c).to_string());
                out.push(';');
            }
            c => out.push(c),
        }
    }
}

/// Writes a start tag, or with `empty` an element without content.
pub(crate) fn tag<N: AsRef<str>, V: AsRef<str>>(
    out: &mut String,
    name: &str,
    attributes: &[(N, V)],
    empty: bool,
) {
    out.push('<');
    out.push_str(name);
    for (i, (key, value)) in attributes.iter().enumerate() {
        out.push_str(if i == 0 { " " } else { "  " });
        out.push_str(key.as_ref());
        out.push_str("=\"");
        escape(out, value.as_ref());
        out.push('"');
    }
    if !attributes.is_empty() {
        out.push(' ');
    }
    out.push_str(if empty { "/>" } else { ">" });
}

/// Writes an end tag.
pub(crate) fn end(out: &mut String, name: &str) {
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

/// A number as FlowJo writes it: the shortest decimal that reads back as
/// the same number, without an exponent. FlowJo stops at ten decimals;
/// FlowGo does not, so that a gate drawn in FlowGo reads back exactly, and
/// a number FlowJo wrote still comes out as FlowJo wrote it.
pub(crate) fn number(value: f64) -> String {
    if value.is_nan() {
        "NaN".into()
    } else if value.is_infinite() {
        if value > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        }
    } else if value == 0.0 {
        "0".into()
    } else {
        value.to_string()
    }
}

/// A statistic's value as FlowJo 10.10.1 stores it: nine decimals below
/// 100,000. Above that FlowJo writes sixteen digits of its own; FlowGo
/// writes the value itself, which FlowJo reads the same way.
pub(crate) fn statistic_value(value: f64) -> String {
    if value.is_finite() && value.abs() < 100_000.0 {
        let text = format!("{value:.9}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        if text == "-0" { "0".into() } else { text.to_owned() }
    } else {
        number(value)
    }
}

/// The attributes of an element being written: the ones it was read with,
/// in their order, with the modelled ones set from the model's fields.
pub(crate) struct Attributes(Vec<(String, String)>);

impl Attributes {
    pub(crate) fn of(read: &[(String, String)]) -> Attributes {
        Attributes(read.to_vec())
    }

    fn find(&mut self, name: &str) -> Option<&mut String> {
        let wanted = local(name);
        self.0
            .iter_mut()
            .find(|(key, _)| local(key) == wanted)
            .map(|(_, value)| value)
    }

    /// Sets an attribute, adding it at the end when it is new.
    pub(crate) fn set(&mut self, name: &str, value: &str) {
        match self.find(name) {
            Some(old) => {
                if old != value {
                    *old = value.to_owned();
                }
            }
            None => self.0.push((name.to_owned(), value.to_owned())),
        }
    }

    /// Adds an attribute unless the element has it.
    pub(crate) fn default(&mut self, name: &str, value: &str) {
        if self.find(name).is_none() {
            self.0.push((name.to_owned(), value.to_owned()));
        }
    }

    /// Sets a number, keeping the text that was read when it means the same
    /// number.
    pub(crate) fn set_number(&mut self, name: &str, value: f64) {
        let same = self
            .find(name)
            .is_some_and(|old| old.trim().parse::<f64>().ok() == Some(value));
        if !same {
            self.set(name, &number(value));
        }
    }

    /// Sets an event count, where anything that is not a count (`-1`) means
    /// none.
    pub(crate) fn set_count(&mut self, name: &str, value: Option<u64>) {
        let same = self
            .find(name)
            .is_some_and(|old| old.trim().parse::<u64>().ok() == value);
        if !same {
            self.set(name, &value.map_or("-1".to_owned(), |count| count.to_string()));
        }
    }

    pub(crate) fn list(&self) -> &[(String, String)] {
        &self.0
    }
}

/// Writes an element kept whole, with everything below it.
pub(crate) fn node(out: &mut String, depth: usize, node: &XmlNode) {
    line(out, depth);
    let empty = node.children.is_empty() && node.text.is_empty();
    tag(out, &node.name, &node.attributes, empty);
    if empty {
        return;
    }
    escape(out, &node.text);
    if !node.children.is_empty() {
        for child in &node.children {
            self::node(out, depth + 1, child);
        }
        line(out, depth);
    }
    end(out, &node.name);
}

/// The element name of a population.
pub(crate) fn population_element(kind: &PopulationKind) -> &'static str {
    match kind {
        PopulationKind::Not(_) => "NotNode",
        PopulationKind::And(_) => "AndNode",
        PopulationKind::Or(_) => "OrNode",
        PopulationKind::Gate(_) | PopulationKind::Other(_) => "Population",
    }
}

/// Writes the start tag of a population.
pub(crate) fn population_open(out: &mut String, node: &PopulationNode, empty: bool) {
    let mut attributes = Attributes::of(&node.attributes);
    attributes.set("name", &node.name);
    attributes.default("annotation", "");
    attributes.default("owningGroup", "");
    attributes.default("expanded", "1");
    attributes.default("sortPriority", "10");
    attributes.set_count("count", node.count);
    tag(out, population_element(&node.kind), attributes.list(), empty);
}

/// Writes the start tag of a sample's `SampleNode`.
pub(crate) fn sample_open(out: &mut String, sample: &Sample, empty: bool) {
    let mut attributes = Attributes::of(&sample.attributes);
    attributes.set("name", &sample.name);
    attributes.default("annotation", "");
    attributes.default("owningGroup", "");
    attributes.default("expanded", "1");
    attributes.default("sortPriority", "10");
    attributes.set_count("count", sample.event_count);
    attributes.set("sampleID", &sample.id);
    tag(out, "SampleNode", attributes.list(), empty);
}

/// Writes the start tag of a group's `GroupNode`.
pub(crate) fn group_open(out: &mut String, group: &Group, empty: bool) {
    let mut attributes = Attributes::of(&group.attributes);
    attributes.set("name", &group.name);
    attributes.default("annotation", "");
    attributes.default("owningGroup", &group.name);
    attributes.default("expanded", "1");
    attributes.default("sortPriority", "10");
    attributes.default("count", "-1");
    tag(out, "GroupNode", attributes.list(), empty);
}

/// Writes a statistic.
pub(crate) fn statistic(out: &mut String, depth: usize, statistic: &StatisticDef) {
    let new = statistic.attributes.is_empty();
    let mut attributes = Attributes::of(&statistic.attributes);
    attributes.set("name", &statistic.name);
    if new {
        attributes.default("annotation", "");
        attributes.default("owningGroup", "");
        attributes.default("expanded", "1");
        attributes.default("sortPriority", "5");
    }
    attributes.set("id", &statistic.parameter);
    attributes.set("ancestor", &statistic.ancestor);
    if new {
        attributes.default("correlate", "");
    }
    if let Some(percent) = statistic.percent {
        attributes.set_number("percent", percent);
    }
    match statistic.value {
        Some(value) => {
            let same = attributes
                .find("value")
                .is_some_and(|old| old.trim().parse::<f64>().ok() == Some(value));
            if !same {
                attributes.set("value", &statistic_value(value));
            }
        }
        None => {
            let stale = attributes
                .find("value")
                .is_some_and(|old| old.trim().parse::<f64>().is_ok_and(|v| !v.is_nan()));
            if new || stale {
                attributes.set("value", "NaN");
            }
        }
    }
    line(out, depth);
    tag(out, "Statistic", attributes.list(), true);
}

/// Writes an axis scale.
pub(crate) fn transform(out: &mut String, depth: usize, axis: &AxisTransform) {
    let name = &axis.transform.element;
    line(out, depth);
    tag(out, name, &axis.transform.attributes, false);
    line(out, depth + 1);
    tag(
        out,
        "data-type:parameter",
        &[("data-type:name", &*axis.parameter)],
        true,
    );
    line(out, depth);
    end(out, name);
}

fn point(out: &mut String, depth: usize, name: &str, point: [f64; 2]) {
    line(out, depth);
    tag::<&str, &str>(out, name, &[], false);
    for value in point {
        line(out, depth + 1);
        tag(
            out,
            "gating:coordinate",
            &[("data-type:value", number(value))],
            true,
        );
    }
    line(out, depth);
    end(out, name);
}

fn dimension(out: &mut String, depth: usize, parameter: &str, ends: [Option<f64>; 2]) {
    let mut attributes: Vec<(&str, String)> = Vec::new();
    if let Some(min) = ends[0] {
        attributes.push(("gating:min", number(min)));
    }
    if let Some(max) = ends[1] {
        attributes.push(("gating:max", number(max)));
    }
    line(out, depth);
    tag(out, "gating:dimension", &attributes, false);
    line(out, depth + 1);
    tag(
        out,
        "data-type:fcs-dimension",
        &[("data-type:name", parameter)],
        true,
    );
    line(out, depth);
    end(out, "gating:dimension");
}

/// The attributes FlowJo gives the outline of a gate, for one FlowGo made.
fn shape_attributes(gate: &GateDef) -> Attributes {
    let new = gate.attributes.is_empty();
    let mut attributes = Attributes::of(&gate.attributes);
    if let GateShape::Ellipse { distance, .. } = &gate.shape {
        attributes.set_number("gating:distance", *distance);
    }
    attributes.set("eventsInside", if gate.events_inside { "1" } else { "0" });
    if new {
        attributes.default("annoOffsetX", "0");
        attributes.default("annoOffsetY", "0");
        attributes.default("tint", "#000000");
        attributes.default("isTinted", "0");
        attributes.default("lineWeight", "Normal");
        attributes.default("userDefined", "1");
        if matches!(gate.shape, GateShape::Rectangle { .. }) {
            attributes.default("percentX", "0");
            attributes.default("percentY", "0");
        }
        attributes.default("quadId", "-1");
    }
    match gate.resolution {
        Some(resolution) => attributes.set("gateResolution", &resolution.to_string()),
        None if new => attributes.default("gateResolution", "256"),
        None => {}
    }
    attributes
}

/// Writes a `Gate` element. `id` and `parent_id` are the ones to write,
/// which for a gate made in FlowGo are not yet in the gate itself. Returns
/// false for a shape FlowGo cannot write, with nothing written.
pub(crate) fn gate(
    out: &mut String,
    depth: usize,
    gate: &GateDef,
    id: Option<&str>,
    parent_id: Option<&str>,
) -> bool {
    let name = match &gate.shape {
        GateShape::Polygon { .. } => "gating:PolygonGate",
        GateShape::Rectangle { .. } => "gating:RectangleGate",
        GateShape::Ellipse { .. } => "gating:EllipsoidGate",
        GateShape::Other { .. } => return false,
    };
    let mut ids: Vec<(&str, &str)> = Vec::new();
    if let Some(id) = id {
        ids.push(("gating:id", id));
    }
    if let Some(parent_id) = parent_id {
        ids.push(("gating:parent_id", parent_id));
    }
    line(out, depth);
    tag(out, "Gate", &ids, false);
    line(out, depth + 1);
    tag(out, name, shape_attributes(gate).list(), false);
    let inner = depth + 2;
    match &gate.shape {
        GateShape::Polygon { x, y, vertices } => {
            dimension(out, inner, x, [None, None]);
            dimension(out, inner, y, [None, None]);
            for vertex in vertices {
                point(out, inner, "gating:vertex", *vertex);
            }
        }
        GateShape::Rectangle { dimensions } => {
            for d in dimensions {
                dimension(out, inner, &d.parameter, [d.min, d.max]);
            }
        }
        GateShape::Ellipse { x, y, foci, edge, .. } => {
            dimension(out, inner, x, [None, None]);
            dimension(out, inner, y, [None, None]);
            for (list, points) in [("gating:foci", foci.as_slice()), ("gating:edge", edge.as_slice())] {
                line(out, inner);
                tag::<&str, &str>(out, list, &[], false);
                for vertex in points {
                    point(out, inner + 1, "gating:vertex", *vertex);
                }
                line(out, inner);
                end(out, list);
            }
        }
        GateShape::Other { .. } => {}
    }
    line(out, depth + 1);
    end(out, name);
    line(out, depth);
    end(out, "Gate");
    true
}

/// Writes the `Dependents` of a boolean node.
pub(crate) fn dependents(out: &mut String, depth: usize, names: &[String]) {
    line(out, depth);
    tag::<&str, &str>(out, "Dependents", &[], names.is_empty());
    if names.is_empty() {
        return;
    }
    for name in names {
        line(out, depth + 1);
        tag(out, "Dependent", &[("name", name)], true);
    }
    line(out, depth);
    end(out, "Dependents");
}

/// Writes what selects a population's events: its `Gate` or `Dependents`.
/// Returns false when there is nothing FlowGo can write.
pub(crate) fn selector(out: &mut String, depth: usize, tree: &Tree<'_>, index: usize) -> bool {
    match &tree.nodes[index].kind {
        PopulationKind::Gate(def) => gate(out, depth, def, tree.ids[index].as_deref(), tree.parent_id(index)),
        PopulationKind::Not(names) | PopulationKind::And(names) | PopulationKind::Or(names) => {
            dependents(out, depth, names);
            true
        }
        PopulationKind::Other(_) => false,
    }
}

/// The plot FlowJo opens for a population, with FlowJo's own defaults.
pub(crate) fn graph(out: &mut String, depth: usize, x: &str, y: &str) {
    let traits = |out: &mut String, size: &str, name: &str| {
        line(out, depth + 2);
        tag(
            out,
            "TextTraits",
            &[
                ("font", "SansSerif"),
                ("size", size),
                ("name", name),
                ("style", "plain"),
                ("color", "#000000"),
                ("background", "#00ffffff"),
                ("just", "left"),
            ],
            true,
        );
    };
    line(out, depth);
    tag(
        out,
        "Graph",
        &[
            ("smoothing", "0"),
            ("backColor", "#ffffff"),
            ("foreColor", "#000000"),
            (
                "type",
                if y.is_empty() && !x.is_empty() {
                    "Histogram"
                } else {
                    "Pseudocolor"
                },
            ),
            ("fast", "1"),
        ],
        false,
    );
    for (dimension, name) in [("x", x), ("y", y)] {
        line(out, depth + 1);
        tag(
            out,
            "Axis",
            &[
                ("dimension", dimension),
                ("name", name),
                ("label", ""),
                ("auto", "auto"),
            ],
            true,
        );
    }
    line(out, depth + 1);
    tag(
        out,
        "GraphSettings",
        &[
            ("level", "5%"),
            ("smoothingHighResolution", "1"),
            ("contourHighResolution", "1"),
            ("histogramSmoothingCount", "0"),
            ("graphResolution", "256"),
            ("showOutliers", "0"),
            ("drawLargeDots", "0"),
            ("dotsToDraw", "8000"),
            ("tint", "le.chartfill.tinted.40"),
            ("lineWeight", "le.lineweight.normal"),
            ("lineStyle", "le.linestyle.solid"),
        ],
        true,
    );
    line(out, depth + 1);
    tag(
        out,
        "GraphEnvironment",
        &[
            ("showGrid", "0"),
            ("showAxes", "tnlTNL"),
            ("showGates", "1"),
            ("showFreqOnPlots", "1"),
            ("showGateNameOnPlots", "1"),
            ("showMedians", "0"),
            ("showUncomped", "0"),
            ("addEventParam", "0"),
            ("lastYAxisName", ""),
        ],
        false,
    );
    traits(out, "11", "Labels");
    traits(out, "11", "LayoutGates");
    traits(out, "9", "Numbers");
    traits(out, "9", "Legend");
    line(out, depth + 2);
    tag(
        out,
        "WindowPosition",
        &[
            ("x", "0"),
            ("y", "0"),
            ("width", "0"),
            ("height", "0"),
            ("displayed", "0"),
            ("panelState", ""),
        ],
        true,
    );
    line(out, depth + 1);
    end(out, "GraphEnvironment");
    line(out, depth);
    end(out, "Graph");
}

/// The parameters a gate is drawn on: x, and y or nothing.
fn axes(kind: &PopulationKind) -> Option<(&str, &str)> {
    let PopulationKind::Gate(gate) = kind else {
        return None;
    };
    match &gate.shape {
        GateShape::Polygon { x, y, .. } | GateShape::Ellipse { x, y, .. } => Some((x, y)),
        GateShape::Rectangle { dimensions } => {
            let x = dimensions.first()?;
            Some((&x.parameter, dimensions.get(1).map_or("", |y| &y.parameter)))
        }
        GateShape::Other { .. } => None,
    }
}

/// The gate ids of a workspace being written. FlowJo gives every gate of a
/// workspace its own.
#[derive(Default)]
pub(crate) struct Ids {
    /// The ids in use.
    pub(crate) taken: HashSet<String>,
    next: u64,
}

impl Ids {
    /// An id no gate has. They are numbered in order, so that the same
    /// workspace is always written the same way.
    fn fresh(&mut self) -> String {
        loop {
            self.next += 1;
            let id = format!("ID{}", 1_000_000_000 + self.next);
            if self.taken.insert(id.clone()) {
                return id;
            }
        }
    }
}

/// A gating tree being written, with the gate ids to write.
pub(crate) struct Tree<'a> {
    pub(crate) nodes: &'a [PopulationNode],
    /// The `gating:id` of each node's gate.
    pub(crate) ids: Vec<Option<String>>,
    /// The children of each node, and after them those of the root.
    children: Vec<Vec<usize>>,
    /// The parameters of the plot of the root: the first two of the sample.
    pub(crate) root_axes: (String, String),
}

impl<'a> Tree<'a> {
    /// Prepares `nodes` for writing. `own` says whether a node already has
    /// its gate id in the file being saved; any other gate keeps its id
    /// only if no gate has taken it, and otherwise gets a new one.
    pub(crate) fn new(
        nodes: &'a [PopulationNode],
        ids: &mut Ids,
        own: impl Fn(&PopulationNode) -> bool,
    ) -> Tree<'a> {
        let mut children = vec![Vec::new(); nodes.len() + 1];
        for (index, node) in nodes.iter().enumerate() {
            // A parent comes before its child; anything else hangs off the root.
            let parent = node.parent.filter(|&p| p < index).unwrap_or(nodes.len());
            children[parent].push(index);
        }
        let ids = nodes
            .iter()
            .map(|node| match &node.kind {
                PopulationKind::Gate(gate) => Some(match &gate.id {
                    Some(id) if own(node) || ids.taken.insert(id.clone()) => id.clone(),
                    _ => ids.fresh(),
                }),
                _ => None,
            })
            .collect();
        Tree {
            nodes,
            ids,
            children,
            root_axes: (String::new(), String::new()),
        }
    }

    /// The children of a node, or of the root.
    pub(crate) fn children(&self, parent: Option<usize>) -> &[usize] {
        &self.children[parent.unwrap_or(self.nodes.len())]
    }

    /// The `gating:parent_id` to write on a node's gate.
    fn parent_id(&self, index: usize) -> Option<&str> {
        let PopulationKind::Gate(gate) = &self.nodes[index].kind else {
            return None;
        };
        if gate.parent_id.is_some() || !self.nodes[index].span.is_empty() {
            return gate.parent_id.as_deref();
        }
        let parent = self.nodes[index].parent.filter(|&p| p < index)?;
        self.ids[parent].as_deref()
    }

    /// The axes of the plot FlowJo opens for a population: those of the
    /// first gate drawn in it, or else its own.
    fn plot_axes(&self, parent: Option<usize>) -> (&str, &str) {
        self.children(parent)
            .iter()
            .find_map(|&child| axes(&self.nodes[child].kind))
            .or_else(|| parent.and_then(|p| axes(&self.nodes[p].kind)))
            .unwrap_or((&self.root_axes.0, &self.root_axes.1))
    }

    /// Writes the default plot of a population, or of the root.
    pub(crate) fn graph(&self, out: &mut String, depth: usize, parent: Option<usize>) {
        let (x, y) = self.plot_axes(parent);
        graph(out, depth, x, y);
    }

    /// Writes a `Subpopulations` element holding `statistics` and the
    /// populations `children`, each with everything below it.
    pub(crate) fn subpopulations(
        &self,
        out: &mut String,
        depth: usize,
        statistics: &[&StatisticDef],
        children: &[usize],
    ) {
        line(out, depth);
        tag::<&str, &str>(out, "Subpopulations", &[], false);
        self.list(out, depth + 1, statistics, children);
        line(out, depth);
        end(out, "Subpopulations");
    }

    /// Writes statistics and populations, one after the other.
    pub(crate) fn list(
        &self,
        out: &mut String,
        depth: usize,
        statistics: &[&StatisticDef],
        children: &[usize],
    ) {
        for statistic in statistics {
            self::statistic(out, depth, statistic);
        }
        for &child in children {
            self.population(out, depth, child);
        }
    }

    /// Writes a population whole, with everything below it.
    pub(crate) fn population(&self, out: &mut String, depth: usize, index: usize) {
        let node = &self.nodes[index];
        let name = population_element(&node.kind);
        line(out, depth);
        population_open(out, node, false);
        self.graph(out, depth + 1, Some(index));
        selector(out, depth + 1, self, index);
        let children = self.children(Some(index));
        if !node.statistics.is_empty() || !children.is_empty() {
            let statistics: Vec<&StatisticDef> = node.statistics.iter().collect();
            self.subpopulations(out, depth + 1, &statistics, children);
        }
        line(out, depth);
        end(out, name);
    }
}

/// Writes the `DataSet` of a sample.
pub(crate) fn data_set(out: &mut String, depth: usize, sample: &Sample) {
    line(out, depth);
    tag(
        out,
        "DataSet",
        &[("uri", &sample.uri), ("sampleID", &sample.id)],
        true,
    );
}

/// Writes a matrix, each of its tags on a line at `depth`.
pub(crate) fn matrix(out: &mut String, depth: usize, matrix: &flowgo_comp::SpilloverMatrix) {
    let text = flowgo_comp::flowjo::write_matrix(matrix);
    let mut level = depth;
    for tag in text.lines() {
        let closing = tag.starts_with("</");
        if closing {
            level = level.saturating_sub(1);
        }
        line(out, level);
        out.push_str(tag);
        if !closing && !tag.ends_with("/>") {
            level += 1;
        }
    }
}

/// Writes the `Group` element of a group: its settings, rules and members.
pub(crate) fn members(out: &mut String, depth: usize, group: &Group) {
    let mut settings = Attributes::of(&group.settings);
    settings.set("name", &group.name);
    settings.default("live", "1");
    settings.default("role", "ws.group.dlog.undefined");
    settings.default("key", "");
    settings.default("synchronized", "1");
    settings.default("foreground", "#000000");
    settings.default("fontStyle", "plain");
    line(out, depth);
    tag(out, "Group", settings.list(), false);
    line(out, depth + 1);
    tag::<&str, &str>(out, "Criteria", &[], group.criteria.is_empty());
    if !group.criteria.is_empty() {
        for Criterion {
            connector,
            keyword,
            function,
            value,
        } in &group.criteria
        {
            line(out, depth + 2);
            tag(
                out,
                "Criterion",
                &[
                    ("connector", connector),
                    ("keyword", keyword),
                    ("function", function),
                    ("value", value),
                ],
                true,
            );
        }
        line(out, depth + 1);
        end(out, "Criteria");
    }
    // FlowJo leaves out a list that holds no sample.
    let lists = [
        ("ManuallyIncludedSamples", &group.manually_included),
        ("BlacklistedSamples", &group.excluded),
        ("SampleRefs", &group.sample_ids),
    ];
    for (name, ids) in lists {
        if ids.is_empty() {
            continue;
        }
        line(out, depth + 1);
        tag::<&str, &str>(out, name, &[], false);
        for id in ids {
            line(out, depth + 2);
            tag(out, "SampleRef", &[("sampleID", id)], true);
        }
        line(out, depth + 1);
        end(out, name);
    }
    line(out, depth + 1);
    tag::<&str, &str>(out, "Keywords", &[], true);
    line(out, depth);
    end(out, "Group");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_flowjo_writes_them() {
        for (value, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (65535.0, "65535"),
            (2147483648.0, "2147483648"),
            (1857.89, "1857.89"),
            (-7260312.308830809, "-7260312.308830809"),
            (3354966.7715146504, "3354966.7715146504"),
            (8.3319298656, "8.3319298656"),
            (8778621.353561666, "8778621.353561666"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e-12, "0.000000000001"),
            (1e21, "1000000000000000000000"),
            (f64::NAN, "NaN"),
        ] {
            assert_eq!(number(value), text);
        }
    }

    #[test]
    fn tags_are_spaced_as_flowjo_spaces_them() {
        let mut out = String::new();
        tag(&mut out, "A", &[("x", "1"), ("y", "a<b & \"c\"")], false);
        tag::<&str, &str>(&mut out, "B", &[], true);
        tag(&mut out, "C", &[("z", "\tq\n")], true);
        assert_eq!(
            out,
            "<A x=\"1\"  y=\"a&lt;b &amp; &quot;c&quot;\" ><B/><C z=\"\tq&#10;\" />"
        );
    }
}
