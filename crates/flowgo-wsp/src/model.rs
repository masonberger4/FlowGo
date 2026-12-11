//! What a FlowJo workspace holds, as plain data.

use std::sync::Arc;

use flowgo_comp::SpilloverMatrix;

use crate::relink::FileIdentity;

/// A byte range of the workspace file, from `start` up to but not including
/// `end`. Every part of the model carries the span it was read from, so the
/// file can be written back with only the edited parts replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Span {
    /// The first byte.
    pub start: u64,
    /// One past the last byte.
    pub end: u64,
}

impl Span {
    /// The number of bytes.
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }

    /// True when the span holds no byte.
    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

/// An element that holds a list of child elements, such as `Subpopulations`,
/// `Transformations` or `SampleList`, and where another can be added to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct ListSpan {
    /// The whole element.
    pub span: Span,
    /// Its start tag. The same as `span` when the element is written empty
    /// (`<Matrices/>`).
    pub open: Span,
    /// Just past its last child element, or past its start tag when it has
    /// none.
    pub last: u64,
}

impl ListSpan {
    /// True when the element is one empty tag (`<Matrices/>`), which has to
    /// be replaced whole to give it a child.
    pub fn is_empty_tag(&self) -> bool {
        self.open.end >= self.span.end
    }
}

/// Where the parts of a population's element are in the file. The sample
/// and group elements that hold a gating tree have the same parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct NodeSpans {
    /// The start tag, which holds the name and the event count.
    pub open: Span,
    /// The `Gate` element, or the `Dependents` of a boolean node.
    pub gate: Option<Span>,
    /// The `Subpopulations` element: the statistics and populations below.
    pub children: Option<ListSpan>,
    /// Just past the last child element, or past the start tag when there
    /// is none.
    pub last: u64,
    /// Just past the element's end tag.
    pub end: u64,
}

impl NodeSpans {
    /// True when the element is one empty tag, with no room for a child.
    pub fn is_empty_tag(&self) -> bool {
        self.open.end >= self.end
    }
}

/// An element kept whole: its name, attributes, children and text.
///
/// The parts of a workspace FlowGo does not act on yet (layouts, tables,
/// plate settings, window positions) are kept this way, so nothing FlowJo
/// wrote is lost and everything can be looked up.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct XmlNode {
    /// The name as written, prefix included (`transforms:biex`).
    pub name: String,
    /// The attributes in file order, names as written, values decoded.
    pub attributes: Vec<(String, String)>,
    /// The child elements in file order.
    pub children: Vec<XmlNode>,
    /// The character data directly inside the element, decoded. White space
    /// between child elements is left out.
    pub text: String,
    /// Where the element is in the file.
    pub span: Span,
    /// Just past its start tag in the file, so that the tag alone can be
    /// written again. Zero for an element that is in no file.
    pub open_end: u64,
}

impl XmlNode {
    /// The name without its prefix.
    pub fn local_name(&self) -> &str {
        local(&self.name)
    }

    /// The value of the attribute with this local name.
    pub fn attr(&self, name: &str) -> Option<&str> {
        attribute(&self.attributes, name)
    }

    /// The attribute read as a number.
    pub fn number(&self, name: &str) -> Option<f64> {
        self.attr(name).and_then(parse_number)
    }

    /// The first child element with this local name.
    pub fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.local_name() == name)
    }

    /// The child elements with this local name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XmlNode> + 'a {
        self.children.iter().filter(move |c| c.local_name() == name)
    }

    /// A new element with these attributes, which is in no file yet.
    pub fn new(name: &str, attributes: &[(&str, &str)]) -> XmlNode {
        XmlNode {
            name: name.to_owned(),
            attributes: attributes
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            ..XmlNode::default()
        }
    }

    /// The element with these children.
    #[must_use]
    pub fn with(mut self, children: Vec<XmlNode>) -> XmlNode {
        self.children = children;
        self
    }

    /// Sets the attribute with this local name, adding it at the end when
    /// the element does not have it.
    pub fn set(&mut self, name: &str, value: &str) {
        match self.attributes.iter_mut().find(|(key, _)| local(key) == name) {
            Some((_, old)) => {
                if old != value {
                    value.clone_into(old);
                }
            }
            None => self.attributes.push((name.to_owned(), value.to_owned())),
        }
    }

    /// Sets an attribute to a number, keeping the text that is there when
    /// it means the same number.
    pub fn set_number(&mut self, name: &str, value: f64) {
        if self.number(name) != Some(value) {
            self.set(name, &crate::write::number(value));
        }
    }

    /// The first child element with this local name, to change.
    pub fn child_mut(&mut self, name: &str) -> Option<&mut XmlNode> {
        self.children.iter_mut().find(|c| c.local_name() == name)
    }

    /// Every element below this one with this local name, in file order.
    pub fn descendants<'a>(&'a self, name: &'a str) -> Vec<&'a XmlNode> {
        let mut found = Vec::new();
        let mut stack: Vec<&XmlNode> = self.children.iter().rev().collect();
        while let Some(node) = stack.pop() {
            if node.local_name() == name {
                found.push(node);
            }
            stack.extend(node.children.iter().rev());
        }
        found
    }
}

pub(crate) fn local(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, local)| local)
}

pub(crate) fn attribute<'a>(attributes: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(key, _)| local(key) == name)
        .map(|(_, value)| value.as_str())
}

pub(crate) fn parse_number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok()
}

/// A FlowJo workspace, read by [`read`](crate::read) or
/// [`read_file`](crate::read_file).
#[derive(Debug, Clone, Default)]
pub struct Workspace {
    /// The attributes of the `Workspace` element (`version`,
    /// `flowJoVersion`, `modDate` and the rest), in file order.
    pub attributes: Vec<(String, String)>,
    /// How FlowJo scales the values of each cytometer.
    pub cytometers: Vec<Cytometer>,
    /// Every distinct compensation or spectral matrix, in file order.
    /// Samples point here by index.
    pub matrices: Vec<Matrix>,
    /// The groups, "All Samples" first as FlowJo writes it.
    pub groups: Vec<Group>,
    /// The samples, in file order.
    pub samples: Vec<Sample>,
    /// Every child of the `Workspace` element in file order. Sections other
    /// than the sample list, the matrices and the groups are kept whole.
    pub sections: Vec<Section>,
    /// Things the reader passed over, such as a gate type it has no rule
    /// for. Reading does not fail on them.
    pub notes: Vec<Note>,
    /// Notes left out because there were more than the limit.
    pub notes_dropped: usize,
    /// The length of the file in bytes.
    pub source_len: u64,
    /// The start tag of the `Workspace` element.
    pub open_span: Span,
    /// The `Matrices` element.
    pub matrices_list: Option<ListSpan>,
    /// The `Groups` element.
    pub groups_list: Option<ListSpan>,
    /// The `SampleList` element.
    pub samples_list: Option<ListSpan>,
}

impl Workspace {
    /// An attribute of the `Workspace` element.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        attribute(&self.attributes, name)
    }

    /// The FlowJo version that wrote the file, such as `10.10.1`.
    pub fn flowjo_version(&self) -> Option<&str> {
        self.attribute("flowJoVersion")
    }

    /// The section with this name, such as `LayoutEditor` or `Experiment`.
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.name == name)
    }

    /// The sample with this `sampleID`.
    pub fn sample(&self, id: &str) -> Option<&Sample> {
        self.samples.iter().find(|s| s.id == id)
    }

    /// The cytometer settings FlowJo applies to a sample: the entry whose
    /// `cyt` equals the sample's `$CYT`.
    pub fn cytometer_of(&self, sample: &Sample) -> Option<&Cytometer> {
        let name = sample.identity.cytometer.as_deref()?;
        self.cytometers.iter().find(|c| c.cyt == name)
    }

    /// The number FlowJo divides a sample's linear values by: 10000 for the
    /// Bio-Rad ZE5, 1 for most cytometers and when the workspace has no
    /// entry for the sample's cytometer.
    pub fn rescale_of(&self, sample: &Sample) -> f64 {
        self.cytometer_of(sample)
            .map(|c| c.linear_rescale)
            .filter(|r| r.is_finite() && *r > 0.0)
            .unwrap_or(1.0)
    }

    /// The matrix applied to a sample.
    pub fn matrix_of(&self, sample: &Sample) -> Option<&SpilloverMatrix> {
        self.matrices.get(sample.matrix?).map(|m| &m.matrix)
    }

    /// The names of a sample's parameters in the order FlowGo numbers them:
    /// the parameters of the FCS file, then the results of the sample's
    /// matrix (`Comp-B5 (575)-A`), each once.
    pub fn parameter_names(&self, sample: &Sample) -> Vec<String> {
        let mut names: Vec<String> = sample.parameters.iter().map(|p| p.name.to_string()).collect();
        for result in self
            .matrix_of(sample)
            .map(SpilloverMatrix::output_names)
            .unwrap_or_default()
        {
            if !names.contains(&result) {
                names.push(result);
            }
        }
        names
    }

    /// The group with this name.
    pub fn group(&self, name: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.name == name)
    }

    /// The tables of the table editor.
    pub fn tables(&self) -> Vec<Table<'_>> {
        self.section("TableEditor")
            .and_then(|s| s.node.as_ref())
            .map(|node| node.children_named("Table").map(|node| Table { node }).collect())
            .unwrap_or_default()
    }

    /// The samples a table has a row for, in the order of its rows: the
    /// members of the table's group, in the group's own order, which is not
    /// always the order of [`samples`](Self::samples).
    ///
    /// A table that names no group, or a group the workspace does not have,
    /// lists every sample. FlowJo's own choice there is not known.
    pub fn table_samples(&self, table: &Table<'_>) -> Vec<&Sample> {
        match self.group(table.group()) {
            Some(group) => group.sample_ids.iter().filter_map(|id| self.sample(id)).collect(),
            None => self.samples.iter().collect(),
        }
    }

    /// The layouts of the layout editor.
    pub fn layouts(&self) -> Vec<Layout<'_>> {
        self.section("LayoutEditor")
            .and_then(|s| s.node.as_ref())
            .map(|node| {
                node.children_named("Layout")
                    .map(|node| Layout { node })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// One child of the `Workspace` element.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// The element's name, such as `SampleList` or `LayoutEditor`.
    pub name: String,
    /// Where it is in the file.
    pub span: Span,
    /// The element kept whole. `None` for the sample list, the matrices and
    /// the groups, which are in [`Workspace::samples`],
    /// [`Workspace::matrices`] and [`Workspace::groups`].
    pub node: Option<XmlNode>,
}

/// Something the reader passed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Where in the file.
    pub offset: u64,
    /// What was passed over and why.
    pub message: String,
}

/// FlowJo's settings for one cytometer model. They decide how raw values
/// become the numbers gates are drawn in.
#[derive(Debug, Clone, PartialEq)]
pub struct Cytometer {
    /// The name FlowJo shows.
    pub name: String,
    /// The `$CYT` value the settings apply to.
    pub cyt: String,
    /// Linear values are divided by this (`linearRescale`). 10000 for the
    /// Bio-Rad ZE5 (`YETI`).
    pub linear_rescale: f64,
    /// Log values are divided by this (`logRescale`).
    pub log_rescale: f64,
    /// The low end of linear axes (`linMin`).
    pub linear_min: f64,
    /// The high end of linear axes (`linMax`).
    pub linear_max: f64,
    /// The low end of log axes (`logMin`).
    pub log_min: f64,
    /// The high end of log axes (`logMax`).
    pub log_max: f64,
    /// Whether the linear range comes from the file's keywords
    /// (`linFromKW`).
    pub linear_from_keywords: bool,
    /// Whether the log range comes from the file's keywords (`logFromKW`).
    pub log_from_keywords: bool,
    /// The default transform of fluorescence parameters, such as `BIEX`.
    pub transform_type: String,
    /// The whole element, with the rules and lists FlowGo does not act on.
    pub node: XmlNode,
}

/// A matrix of the workspace.
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    /// The matrix, ready for `flowgo_comp::Unmixer`.
    pub matrix: SpilloverMatrix,
    /// FlowJo's `transforms:id`, when it wrote one.
    pub id: Option<String>,
    /// True when the matrix is in the workspace's `Matrices` list, false
    /// when it was only found on a sample.
    pub listed: bool,
    /// Where its first copy is in the file.
    pub span: Span,
}

/// A group of samples.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Group {
    /// The group's name.
    pub name: String,
    /// The attributes of its `GroupNode` element.
    pub attributes: Vec<(String, String)>,
    /// The attributes of its `Group` element (colour, font style, role).
    pub settings: Vec<(String, String)>,
    /// The rules that put samples in the group by keyword.
    pub criteria: Vec<Criterion>,
    /// The `sampleID` of each member, in the order FlowJo lists and exports
    /// them.
    pub sample_ids: Vec<String>,
    /// Members added by hand.
    pub manually_included: Vec<String>,
    /// Samples kept out by hand.
    pub excluded: Vec<String>,
    /// The gates of the group itself, which FlowJo copies to its samples.
    pub populations: Vec<PopulationNode>,
    /// Statistics on the group's root.
    pub statistics: Vec<StatisticDef>,
    /// Where the group is in the file.
    pub span: Span,
    /// The parts of its `GroupNode` element.
    pub node: NodeSpans,
    /// Its `Group` element, which holds the settings, rules and members.
    pub members_span: Option<Span>,
}

/// One rule of a group: `keyword function value`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Criterion {
    /// How it joins the rule before it: `And` or `Or`.
    pub connector: String,
    /// The keyword tested.
    pub keyword: String,
    /// The test, such as `Contains`.
    pub function: String,
    /// The value tested against.
    pub value: String,
}

/// The name of one parameter of a sample's FCS file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParameterName {
    /// `$PnN`, the name gates and statistics use.
    pub name: Arc<str>,
    /// `$PnS`, the stain label, or empty.
    pub label: Arc<str>,
}

/// One sample of the workspace.
#[derive(Debug, Clone, Default)]
pub struct Sample {
    /// FlowJo's `sampleID`, which groups, tables and layouts refer to.
    pub id: String,
    /// The name FlowJo shows, usually the file name.
    pub name: String,
    /// Where the FCS file was when FlowJo saved the workspace. This is a
    /// path on someone's computer: do not log it.
    pub uri: String,
    /// What identifies the FCS file, for finding it again with
    /// [`relink`](crate::relink).
    pub identity: FileIdentity,
    /// The sample's parameters, from the `$PnN` and `$PnS` keywords FlowJo
    /// copied. The first [`file_parameter_count`](Self::file_parameter_count)
    /// are the FCS file's own; FlowJo lists the results of the sample's
    /// matrix after them. Samples with the same parameters share one list.
    pub parameters: Arc<[ParameterName]>,
    /// How many of [`parameters`](Self::parameters) are in the FCS file
    /// (`$PAR`).
    pub file_parameter_count: usize,
    /// The axis scale of each parameter.
    pub transforms: Vec<AxisTransform>,
    /// The sample's matrix, as an index into [`Workspace::matrices`].
    pub matrix: Option<usize>,
    /// The number of events FlowJo recorded.
    pub event_count: Option<u64>,
    /// The attributes of the `SampleNode` element.
    pub attributes: Vec<(String, String)>,
    /// The gating tree, parents before children.
    pub populations: Vec<PopulationNode>,
    /// Statistics of the whole sample.
    pub statistics: Vec<StatisticDef>,
    /// How many FCS keywords FlowJo copied into the workspace. They are not
    /// kept in memory; [`read_keywords`](crate::read_keywords) reads them
    /// from the file when asked.
    pub keyword_count: usize,
    /// Where the copied keywords are in the file.
    pub keywords_span: Option<Span>,
    /// Keywords set in the workspace, by name and value. [`save`](crate::save)
    /// writes each over the copied keyword of the same name, compared
    /// without regard to case, or adds it, and keeps the rest as the file
    /// has them. Empty when the reader makes the sample: a value FlowJo
    /// copied, edited or not, is among the copied keywords.
    pub keyword_edits: Vec<(String, String)>,
    /// Children of the `Sample` element the reader has no rule for, by name
    /// and place.
    pub other: Vec<(String, Span)>,
    /// Where the sample is in the file.
    pub span: Span,
    /// Its `DataSet` element.
    pub dataset_span: Option<Span>,
    /// Its own copy of its matrix.
    pub matrix_span: Option<Span>,
    /// Its `Transformations` element.
    pub transforms_list: Option<ListSpan>,
    /// The parts of its `SampleNode` element.
    pub node: NodeSpans,
}

impl Sample {
    /// The parameters of the FCS file itself.
    pub fn file_parameters(&self) -> &[ParameterName] {
        &self.parameters[..self.file_parameter_count.min(self.parameters.len())]
    }

    /// The file name at the end of [`uri`](Self::uri), decoded.
    pub fn file_name(&self) -> Option<String> {
        crate::relink::uri_file_name(&self.uri)
    }

    /// The transform of the parameter with this name.
    pub fn transform(&self, parameter: &str) -> Option<&TransformDef> {
        self.transforms
            .iter()
            .find(|t| &*t.parameter == parameter)
            .map(|t| &*t.transform)
    }

    /// The names of a population and its ancestors, outermost first.
    pub fn path(&self, population: usize) -> Vec<&str> {
        path(&self.populations, population)
    }
}

pub(crate) fn path(populations: &[PopulationNode], index: usize) -> Vec<&str> {
    let mut names = Vec::new();
    let mut at = Some(index);
    while let Some(node) = at.and_then(|i| populations.get(i)) {
        names.push(node.name.as_str());
        // A parent always comes before its child, which rules out a cycle.
        at = node.parent.filter(|&p| Some(p) < at);
    }
    names.reverse();
    names
}

/// The axis scale of one parameter of one sample.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisTransform {
    /// The parameter's name (`$PnN`, or the name of a matrix result).
    pub parameter: Arc<str>,
    /// The scale. Equal scales are shared.
    pub transform: Arc<TransformDef>,
    /// Where its element is in the file. Empty for a scale that was not
    /// read from a file.
    pub span: Span,
}

/// A transform element as FlowJo wrote it: `transforms:biex`,
/// `transforms:linear`, `transforms:log` and others.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct TransformDef {
    /// The element's name as written, such as `transforms:biex`.
    pub element: String,
    /// Its attributes in file order, names as written.
    pub attributes: Vec<(String, String)>,
}

impl TransformDef {
    /// The kind of scale: `biex`, `linear`, `log`, `fasinh`, `logicle`,
    /// `hyperlog` or whatever else the element is called.
    pub fn kind(&self) -> &str {
        local(&self.element)
    }

    /// An attribute read as a number, by local name (`maxRange`).
    pub fn number(&self, name: &str) -> Option<f64> {
        attribute(&self.attributes, name).and_then(parse_number)
    }
}

/// One population of a gating tree.
#[derive(Debug, Clone, PartialEq)]
pub struct PopulationNode {
    /// Its name.
    pub name: String,
    /// The index of its parent in the same list, or `None` when it is gated
    /// from the whole sample.
    pub parent: Option<usize>,
    /// What selects its events.
    pub kind: PopulationKind,
    /// The event count FlowJo stored, when it had computed one.
    pub count: Option<u64>,
    /// The attributes of its element (`annotation`, `owningGroup` and the
    /// rest).
    pub attributes: Vec<(String, String)>,
    /// The statistics FlowJo shows under it.
    pub statistics: Vec<StatisticDef>,
    /// Where it is in the file, children included. Empty for a population
    /// that was not read from a file.
    pub span: Span,
    /// Where its parts are in the file.
    pub spans: NodeSpans,
}

/// What selects the events of a population.
#[derive(Debug, Clone, PartialEq)]
pub enum PopulationKind {
    /// A gate drawn on one or two parameters.
    Gate(GateDef),
    /// The parent's events that are not in the named population (FlowJo's
    /// `NotNode`).
    Not(Vec<String>),
    /// The parent's events in every named population (`AndNode`).
    And(Vec<String>),
    /// The parent's events in at least one named population (`OrNode`).
    Or(Vec<String>),
    /// Something the reader has no rule for. The text says what.
    Other(String),
}

/// A gate as FlowJo wrote it, with parameters by name.
#[derive(Debug, Clone, PartialEq)]
pub struct GateDef {
    /// FlowJo's `gating:id`.
    pub id: Option<String>,
    /// FlowJo's `gating:parent_id`.
    pub parent_id: Option<String>,
    /// The outline.
    pub shape: GateShape,
    /// False when the gate selects the events outside the outline
    /// (`eventsInside="0"`).
    pub events_inside: bool,
    /// `gateResolution`, the grid FlowJo evaluates the gate on.
    pub resolution: Option<u32>,
    /// The attributes of the shape element (tint, line weight, label
    /// position).
    pub attributes: Vec<(String, String)>,
}

/// The outline of a gate.
#[derive(Debug, Clone, PartialEq)]
pub enum GateShape {
    /// A polygon, vertices in data units.
    Polygon {
        /// The parameter on the x axis.
        x: String,
        /// The parameter on the y axis.
        y: String,
        /// The corners, each `[x, y]`.
        vertices: Vec<[f64; 2]>,
    },
    /// A rectangle (two dimensions) or a range (one), ends in data units.
    /// FlowJo also writes each quadrant of a quadrant gate this way, with
    /// one end of each dimension left out.
    Rectangle {
        /// One entry per axis.
        dimensions: Vec<GateDimension>,
    },
    /// An ellipse. Unlike the other shapes its numbers are in FlowJo's 256
    /// by 256 display grid, not data units.
    Ellipse {
        /// The parameter on the x axis.
        x: String,
        /// The parameter on the y axis.
        y: String,
        /// The two foci.
        foci: [[f64; 2]; 2],
        /// The four points FlowJo stores on the outline.
        edge: Vec<[f64; 2]>,
        /// The sum of the distances to the foci at the outline.
        distance: f64,
    },
    /// A shape the reader has no rule for, by element name.
    Other {
        /// The element's local name, such as `CurlyQuad`.
        element: String,
    },
}

/// One axis of a rectangle or range gate.
#[derive(Debug, Clone, PartialEq)]
pub struct GateDimension {
    /// The parameter.
    pub parameter: String,
    /// The low end, or `None` when open.
    pub min: Option<f64>,
    /// The high end, or `None` when open.
    pub max: Option<f64>,
}

/// A statistic FlowJo shows under a population, with the value it stored.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatisticDef {
    /// FlowJo's name for it, such as `Geometric Mean` or
    /// `fj.stat.freqofparent`.
    pub name: String,
    /// The parameter it is computed on (`$PnN`), or empty.
    pub parameter: String,
    /// The ancestor a "frequency of" refers to, or empty.
    pub ancestor: String,
    /// The percentile asked for, on a percentile statistic.
    pub percent: Option<f64>,
    /// The value FlowJo stored. `None` when it had not computed one.
    pub value: Option<f64>,
    /// Every attribute of the element.
    pub attributes: Vec<(String, String)>,
    /// Where it is in the file. Empty for a statistic that was not read
    /// from a file.
    pub span: Span,
}

/// A table of the table editor.
#[derive(Debug, Clone, Copy)]
pub struct Table<'a> {
    node: &'a XmlNode,
}

impl<'a> Table<'a> {
    /// A view over a `Table` element.
    pub fn from_node(node: &'a XmlNode) -> Table<'a> {
        Table { node }
    }

    /// The table's name.
    pub fn name(&self) -> &'a str {
        self.node.attr("name").unwrap_or_default()
    }

    /// The group whose samples the table lists.
    pub fn group(&self) -> &'a str {
        self.iteration("groupName")
    }

    /// How the table iterates, such as `SAMPLE`.
    pub fn iteration_type(&self) -> &'a str {
        self.iteration("iterationType")
    }

    fn iteration(&self, name: &str) -> &'a str {
        self.node
            .child("Iteration")
            .and_then(|i| i.attr(name))
            .unwrap_or_default()
    }

    /// The columns, left to right.
    pub fn columns(&self) -> Vec<TableColumn<'a>> {
        self.node
            .children_named("TColumn")
            .map(|node| TableColumn { node })
            .collect()
    }

    /// The whole element.
    pub fn node(&self) -> &'a XmlNode {
        self.node
    }
}

/// One column of a table. Values are FlowJo's own strings.
#[derive(Debug, Clone, Copy)]
pub struct TableColumn<'a> {
    node: &'a XmlNode,
}

impl<'a> TableColumn<'a> {
    fn text(&self, name: &str) -> &'a str {
        self.node.attr(name).unwrap_or_default()
    }

    /// The population, names joined by `/`, empty for the whole sample.
    pub fn analysis_path(&self) -> &'a str {
        self.text("analysisPath")
    }

    /// FlowJo's name of the statistic, such as `fj.stat.freqofparent`.
    pub fn statistic(&self) -> &'a str {
        self.text("statistic")
    }

    /// The parameter's `$PnN`: the part of `parameterName` before ` :: `.
    pub fn parameter(&self) -> &'a str {
        let full = self.text("parameterName");
        full.split_once(" :: ").map_or(full, |(name, _)| name)
    }

    /// The parameter's stain label: the part of `parameterName` after
    /// ` :: `, or empty.
    pub fn parameter_label(&self) -> &'a str {
        self.text("parameterName")
            .split_once(" :: ")
            .map_or("", |(_, label)| label)
    }

    /// The column's name.
    pub fn name(&self) -> &'a str {
        self.text("name")
    }

    /// The name the user gave the column, or empty.
    pub fn rename(&self) -> &'a str {
        self.text("rename")
    }

    /// The formula of a formula column, or empty.
    pub fn formula(&self) -> &'a str {
        self.text("formula")
    }

    /// What the column holds, such as `statistic` or `keyword`.
    pub fn value_type(&self) -> &'a str {
        self.text("valueType")
    }

    /// The keyword of a keyword column, or empty.
    pub fn keyword(&self) -> &'a str {
        self.text("keyword")
    }

    /// The ancestor of a "frequency of" column, or empty.
    pub fn ancestor(&self) -> &'a str {
        self.text("ancestor")
    }

    /// The percentile of a percentile column.
    pub fn percentile(&self) -> Option<f64> {
        self.node.number("percentile")
    }

    /// True when the column is hidden.
    pub fn hidden(&self) -> bool {
        self.text("ishiddencolumn") == "1"
    }

    /// The whole element.
    pub fn node(&self) -> &'a XmlNode {
        self.node
    }
}

/// A layout of the layout editor: a view over the element as FlowJo wrote
/// it. [`crate::layout`] reads its plots as plain values.
#[derive(Debug, Clone, Copy)]
pub struct Layout<'a> {
    node: &'a XmlNode,
}

impl<'a> Layout<'a> {
    /// The layout's name.
    pub fn name(&self) -> &'a str {
        self.node.attr("name").unwrap_or_default()
    }

    /// The group the layout iterates over.
    pub fn group(&self) -> &'a str {
        self.node
            .child("Iteration")
            .and_then(|i| i.attr("groupName"))
            .unwrap_or_default()
    }

    /// The plots on the page.
    pub fn charts(&self) -> Vec<LayoutChart<'a>> {
        self.node
            .descendants("ChartData")
            .into_iter()
            .map(|node| LayoutChart { node })
            .collect()
    }

    /// The whole element.
    pub fn node(&self) -> &'a XmlNode {
        self.node
    }
}

/// One plot of a layout.
#[derive(Debug, Clone, Copy)]
pub struct LayoutChart<'a> {
    node: &'a XmlNode,
}

impl<'a> LayoutChart<'a> {
    /// The plot's place on the page: x, y, width and height.
    pub fn frame(&self) -> [f64; 4] {
        ["x", "y", "width", "height"].map(|name| self.node.number(name).unwrap_or(0.0))
    }

    /// The kind of plot, such as `Histogram` or `Pseudocolor`.
    pub fn graph_type(&self) -> &'a str {
        self.node
            .child("Graph")
            .and_then(|g| g.attr("type"))
            .unwrap_or_default()
    }

    /// The parameter on an axis: `x` or `y`.
    pub fn axis(&self, dimension: &str) -> &'a str {
        self.node
            .child("Graph")
            .into_iter()
            .flat_map(|g| g.children_named("Axis"))
            .find(|a| a.attr("dimension") == Some(dimension))
            .and_then(|a| a.attr("name"))
            .unwrap_or_default()
    }

    /// The populations drawn, each as a `sampleID` and a population path.
    pub fn layers(&self) -> Vec<(&'a str, &'a str)> {
        self.node
            .descendants("DataLayer")
            .into_iter()
            .map(|layer| {
                (
                    layer.attr("sampleID").unwrap_or_default(),
                    layer.attr("path").unwrap_or_default(),
                )
            })
            .collect()
    }

    /// The whole element.
    pub fn node(&self) -> &'a XmlNode {
        self.node
    }
}
