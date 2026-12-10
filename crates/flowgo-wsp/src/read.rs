//! Reads a workspace in one pass over the file.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use flowgo_comp::flowjo::read_matrix;

use crate::error::WspError;
use crate::model::{
    AxisTransform, Criterion, Cytometer, GateDef, GateDimension, GateShape, Group, ListSpan, Matrix,
    NodeSpans, Note, ParameterName, PopulationKind, PopulationNode, Sample, Section, Span, StatisticDef,
    TransformDef, Workspace, XmlNode, attribute, local, parse_number,
};
use crate::xml::{self, Kind, Token, XmlReader};

/// Limits on what [`read_with`] accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadOptions {
    /// The longest single tag or run of text accepted, in bytes. The reader
    /// holds one tag at a time, so this bounds its memory. FlowJo writes
    /// keyword values of a few hundred kilobytes.
    pub max_token_bytes: usize,
    /// The most notes kept in [`Workspace::notes`].
    pub max_notes: usize,
}

impl Default for ReadOptions {
    /// 256 MiB a tag and 1,000 notes.
    fn default() -> ReadOptions {
        ReadOptions {
            max_token_bytes: 256 << 20,
            max_notes: 1000,
        }
    }
}

/// Reads a workspace from `source`, which is read once from start to end.
///
/// The copied FCS keywords, most of a FlowJo workspace, are passed over as
/// they go by: only the few that name the file and its parameters are kept.
pub fn read<R: Read>(source: R) -> Result<Workspace, WspError> {
    read_with(source, &ReadOptions::default())
}

/// Reads the workspace at `path`.
pub fn read_file(path: impl AsRef<Path>) -> Result<Workspace, WspError> {
    read(File::open(path)?)
}

/// [`read`] with other limits.
pub fn read_with<R: Read>(source: R, options: &ReadOptions) -> Result<Workspace, WspError> {
    Importer {
        xml: XmlReader::new(source, options.max_token_bytes),
        ws: Workspace::default(),
        last_end: 0,
        inner_end: 0,
        max_notes: options.max_notes,
        names: Interner::default(),
        transforms: HashSet::new(),
        parameter_lists: HashSet::new(),
        matrix_index: HashMap::new(),
    }
    .run()
}

/// Calls `each` with the name and value of every FCS keyword FlowJo copied
/// into the workspace for `sample`, in file order.
///
/// `source` is the workspace file the sample was read from. Only the
/// sample's keywords are read, one at a time, so nothing is held.
pub fn read_keywords<R: Read + Seek>(
    source: &mut R,
    sample: &Sample,
    mut each: impl FnMut(&str, &str),
) -> Result<(), WspError> {
    let Some(span) = sample.keywords_span else {
        return Ok(());
    };
    source.seek(SeekFrom::Start(span.start))?;
    let mut xml = XmlReader::new(source.take(span.len()), ReadOptions::default().max_token_bytes);
    match xml.next()? {
        Some(token) if token.kind == Kind::Start && token.local() == b"Keywords" => {}
        _ => {
            return Err(WspError::Span(
                "the sample's keywords are not where they were".into(),
            ));
        }
    }
    while let Some(token) = xml.next()? {
        if token.kind != Kind::Start || token.local() != b"Keyword" {
            continue;
        }
        let (mut name, mut value) = (None, None);
        for attr in token.attrs() {
            let (key, raw) = attr?;
            match xml::local(key) {
                b"name" => name = Some(raw),
                b"value" => value = Some(raw),
                _ => {}
            }
        }
        let name = xml::decode(name.unwrap_or_default(), true, token.span.start)?;
        let value = xml::decode(value.unwrap_or_default(), true, token.span.start)?;
        each(&name, &value);
    }
    Ok(())
}

/// A start tag, copied out of the reader.
struct Open {
    /// The name without its prefix.
    name: String,
    /// The name as written.
    qname: String,
    attrs: Vec<(String, String)>,
    span: Span,
}

impl Open {
    fn attr(&self, name: &str) -> Option<&str> {
        attribute(&self.attrs, name)
    }

    fn text(&self, name: &str) -> String {
        self.attr(name).unwrap_or_default().to_owned()
    }
}

fn owned(token: &Token<'_>) -> Result<Open, WspError> {
    let qname = token.name()?.to_owned();
    let mut attrs = Vec::new();
    for attr in token.attrs() {
        let (name, value) = attr?;
        let name = std::str::from_utf8(name)
            .map_err(|_| WspError::xml(token.span.start, "an attribute name that is not UTF-8"))?;
        attrs.push((
            name.to_owned(),
            xml::decode(value, true, token.span.start)?.into_owned(),
        ));
    }
    Ok(Open {
        name: local(&qname).to_owned(),
        qname,
        attrs,
        span: token.span,
    })
}

/// Shares equal strings.
#[derive(Default)]
struct Interner {
    strings: HashSet<Arc<str>>,
}

impl Interner {
    fn get(&mut self, text: &str) -> Arc<str> {
        if let Some(shared) = self.strings.get(text) {
            return Arc::clone(shared);
        }
        let shared: Arc<str> = Arc::from(text);
        self.strings.insert(Arc::clone(&shared));
        shared
    }
}

/// A count attribute: FlowJo writes -1 for "not computed".
fn count(text: Option<&str>) -> Option<u64> {
    text?.trim().parse::<u64>().ok()
}

/// The keywords the reader keeps. Everything else goes by.
enum Field {
    Fil,
    Events,
    ParameterCount,
    Date,
    StartTime,
    EndTime,
    Cytometer,
    Plate,
    PlateName,
    Well,
    ParameterName(usize),
    ParameterLabel(usize),
}

/// `$PnN` and `$PnS` of one parameter, as they turn up.
type NameAndLabel = (Option<Arc<str>>, Option<Arc<str>>);

/// The most parameters a sample is allowed to name.
const MAX_PARAMETERS: usize = 100_000;

fn wanted(name: &str) -> Option<Field> {
    let name = name.trim();
    let fixed = match name.to_ascii_uppercase().as_str() {
        "$FIL" => Some(Field::Fil),
        "$TOT" => Some(Field::Events),
        "$PAR" => Some(Field::ParameterCount),
        "$DATE" => Some(Field::Date),
        "$BTIM" => Some(Field::StartTime),
        "$ETIM" => Some(Field::EndTime),
        "$CYT" => Some(Field::Cytometer),
        "$PLATEID" | "PLATE ID" => Some(Field::Plate),
        "$PLATENAME" | "PLATE NAME" => Some(Field::PlateName),
        "$WELLID" | "WELL ID" => Some(Field::Well),
        _ => None,
    };
    if fixed.is_some() {
        return fixed;
    }
    // $PnN and $PnS.
    let digits = name.strip_prefix("$P").or_else(|| name.strip_prefix("$p"))?;
    let (number, kind) = digits.split_at(digits.len().checked_sub(1)?);
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let index = number.parse::<usize>().ok()?.checked_sub(1)?;
    if index >= MAX_PARAMETERS {
        return None;
    }
    match kind {
        "N" | "n" => Some(Field::ParameterName(index)),
        "S" | "s" => Some(Field::ParameterLabel(index)),
        _ => None,
    }
}

/// Where the population reader is in the tree.
#[derive(Clone, Copy)]
enum Level {
    /// Inside the `Subpopulations` of this node, or of the root, with the
    /// span of its start tag.
    Children(Option<usize>, Span),
    /// Inside this node's own element.
    Node(usize),
}

struct Importer<R> {
    xml: XmlReader<R>,
    ws: Workspace,
    /// Offset just past the end tag read last.
    last_end: u64,
    /// What `last_end` was before that end tag: inside an element that has
    /// just ended, the end of its last child.
    inner_end: u64,
    max_notes: usize,
    names: Interner,
    transforms: HashSet<Arc<TransformDef>>,
    parameter_lists: HashSet<Arc<[ParameterName]>>,
    /// Matrices already read, by name.
    matrix_index: HashMap<String, Vec<usize>>,
}

impl<R: Read> Importer<R> {
    fn run(mut self) -> Result<Workspace, WspError> {
        let root = loop {
            match self.xml.next()? {
                None => return Err(WspError::NotAWorkspace("the file holds no XML element".into())),
                Some(token) if token.kind == Kind::Start => break owned(&token)?,
                Some(_) => {}
            }
        };
        if root.name != "Workspace" {
            return Err(WspError::NotAWorkspace(format!(
                "its outermost element is <{}>, not <Workspace>",
                root.qname
            )));
        }
        self.ws.attributes = root.attrs;
        self.ws.open_span = root.span;
        while let Some(el) = self.open()? {
            let (name, start) = (el.name.clone(), el.span.start);
            let node = match name.as_str() {
                "SampleList" => {
                    self.read_samples()?;
                    self.ws.samples_list.get_or_insert(self.list_span(el.span));
                    None
                }
                "Matrices" => {
                    self.read_matrices()?;
                    self.ws.matrices_list.get_or_insert(self.list_span(el.span));
                    None
                }
                "Groups" => {
                    self.read_groups()?;
                    self.ws.groups_list.get_or_insert(self.list_span(el.span));
                    None
                }
                _ => {
                    let node = self.read_node(el)?;
                    if name == "Cytometers" {
                        self.ws
                            .cytometers
                            .extend(node.children_named("Cytometer").map(cytometer));
                    }
                    Some(node)
                }
            };
            let span = Span {
                start,
                end: self.last_end,
            };
            self.ws.sections.push(Section { name, span, node });
        }
        // Whatever follows the root must still be well formed.
        while self.xml.next()?.is_some() {}
        self.ws.source_len = self.xml.offset();
        Ok(self.ws)
    }

    fn early(&self) -> WspError {
        WspError::xml(self.xml.offset(), "the file ends early")
    }

    fn note(&mut self, offset: u64, message: String) {
        if self.ws.notes.len() < self.max_notes {
            self.ws.notes.push(Note { offset, message });
        } else {
            self.ws.notes_dropped += 1;
        }
    }

    /// The next child element of the element being read, or `None` at its
    /// end tag.
    fn open(&mut self) -> Result<Option<Open>, WspError> {
        loop {
            let Some(token) = self.xml.next()? else {
                return Err(self.early());
            };
            match token.kind {
                Kind::Start => return owned(&token).map(Some),
                Kind::End => {
                    self.inner_end = self.last_end;
                    self.last_end = token.span.end;
                    return Ok(None);
                }
                _ => {}
            }
        }
    }

    /// The list element that [`open`](Self::open) has just reached the end
    /// of, given its start tag.
    fn list_span(&self, open: Span) -> ListSpan {
        ListSpan {
            span: Span {
                start: open.start,
                end: self.last_end,
            },
            open,
            last: self.inner_end.max(open.end),
        }
    }

    /// Reads past the element whose start tag came last.
    fn skip(&mut self) -> Result<(), WspError> {
        let outside = self.xml.depth().saturating_sub(1);
        self.last_end = self.xml.skip_to_depth(outside)?;
        Ok(())
    }

    /// Reads the element whose start tag came last, whole.
    fn read_node(&mut self, open: Open) -> Result<XmlNode, WspError> {
        let node = |open: Open| XmlNode {
            name: open.qname,
            attributes: open.attrs,
            span: open.span,
            open_end: open.span.end,
            ..XmlNode::default()
        };
        let mut stack = vec![node(open)];
        loop {
            let Some(token) = self.xml.next()? else {
                return Err(self.early());
            };
            match token.kind {
                Kind::Start => stack.push(node(owned(&token)?)),
                Kind::End => {
                    let end = token.span.end;
                    self.last_end = end;
                    let Some(mut done) = stack.pop() else {
                        return Err(WspError::xml(end, "an end tag with nothing open"));
                    };
                    done.span.end = end;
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
    }

    fn read_matrices(&mut self) -> Result<(), WspError> {
        while let Some(el) = self.open()? {
            if el.name == "spilloverMatrix" {
                self.read_matrix(el, true)?;
            } else {
                self.skip()?;
            }
        }
        Ok(())
    }

    /// Reads the matrix whose start tag came last and returns its index in
    /// the workspace's list. FlowJo repeats a matrix on every sample it is
    /// applied to; equal ones are kept once.
    fn read_matrix(&mut self, el: Open, listed: bool) -> Result<Option<usize>, WspError> {
        self.xml.capture_from_last();
        let skipped = self.skip();
        let raw = self.xml.end_capture();
        skipped?;
        let span = Span {
            start: el.span.start,
            end: self.last_end,
        };
        let parsed = String::from_utf8(raw)
            .map_err(|_| "it is not UTF-8".to_owned())
            .and_then(|text| read_matrix(&text).map_err(|e| e.to_string()));
        let matrix = match parsed {
            Ok(matrix) => matrix,
            Err(why) => {
                self.note(span.start, format!("a matrix was passed over: {why}"));
                return Ok(None);
            }
        };
        let known = self.matrix_index.entry(matrix.name.clone()).or_default();
        let index = match known
            .iter()
            .copied()
            .find(|&i| self.ws.matrices[i].matrix == matrix)
        {
            Some(index) => index,
            None => {
                known.push(self.ws.matrices.len());
                self.ws.matrices.push(Matrix {
                    matrix,
                    id: el.attr("id").map(str::to_owned),
                    listed: false,
                    span,
                });
                self.ws.matrices.len() - 1
            }
        };
        self.ws.matrices[index].listed |= listed;
        Ok(Some(index))
    }

    fn read_samples(&mut self) -> Result<(), WspError> {
        while let Some(el) = self.open()? {
            if el.name == "Sample" {
                self.read_sample(el)?;
            } else {
                self.skip()?;
            }
        }
        Ok(())
    }

    fn read_sample(&mut self, el: Open) -> Result<(), WspError> {
        let mut sample = Sample {
            span: el.span,
            ..Sample::default()
        };
        while let Some(child) = self.open()? {
            match child.name.as_str() {
                "DataSet" => {
                    sample.uri = child.text("uri");
                    sample.id = child.text("sampleID");
                    self.skip()?;
                    sample.dataset_span = Some(Span {
                        start: child.span.start,
                        end: self.last_end,
                    });
                }
                "spilloverMatrix" => {
                    let start = child.span.start;
                    sample.matrix = self.read_matrix(child, false)?;
                    sample.matrix_span = Some(Span {
                        start,
                        end: self.last_end,
                    });
                }
                "Transformations" => {
                    sample.transforms = self.read_transforms()?;
                    sample.transforms_list = Some(self.list_span(child.span));
                }
                "Keywords" => self.read_keywords(&mut sample, child.span.start)?,
                "SampleNode" => {
                    sample.name = child.text("name");
                    if sample.id.is_empty() {
                        sample.id = child.text("sampleID");
                    }
                    sample.event_count = count(child.attr("count"));
                    sample.attributes = child.attrs;
                    sample.node.open = child.span;
                    while let Some(inner) = self.open()? {
                        if inner.name == "Subpopulations" && sample.node.children.is_none() {
                            sample.node.children = Some(self.read_populations(
                                inner.span,
                                &mut sample.populations,
                                &mut sample.statistics,
                            )?);
                        } else {
                            self.skip()?;
                        }
                    }
                    sample.node.last = self.inner_end.max(child.span.end);
                    sample.node.end = self.last_end;
                }
                _ => {
                    self.skip()?;
                    let span = Span {
                        start: child.span.start,
                        end: self.last_end,
                    };
                    sample.other.push((child.qname, span));
                }
            }
        }
        sample.span.end = self.last_end;
        sample.identity.file_name = sample.file_name();
        self.ws.samples.push(sample);
        Ok(())
    }

    fn read_transforms(&mut self) -> Result<Vec<AxisTransform>, WspError> {
        let mut transforms = Vec::new();
        while let Some(el) = self.open()? {
            let start = el.span.start;
            let def = TransformDef {
                element: el.qname,
                attributes: el.attrs,
            };
            let mut parameter = None;
            while let Some(inner) = self.open()? {
                if inner.name == "parameter" && parameter.is_none() {
                    parameter = inner.attr("name").map(|name| self.names.get(name));
                }
                self.skip()?;
            }
            let Some(parameter) = parameter else {
                self.note(start, format!("<{}> names no parameter", def.element));
                continue;
            };
            let transform = match self.transforms.get(&def) {
                Some(shared) => Arc::clone(shared),
                None => {
                    let shared = Arc::new(def);
                    self.transforms.insert(Arc::clone(&shared));
                    shared
                }
            };
            let span = Span {
                start,
                end: self.last_end,
            };
            transforms.push(AxisTransform {
                parameter,
                transform,
                span,
            });
        }
        Ok(transforms)
    }

    /// Passes over the FCS keywords FlowJo copied into the sample, keeping
    /// the few that identify the file and name its parameters.
    fn read_keywords(&mut self, sample: &mut Sample, start: u64) -> Result<(), WspError> {
        let mut parameters: Vec<NameAndLabel> = Vec::new();
        let mut file_parameters = None;
        let mut depth = 0usize;
        loop {
            let Some(token) = self.xml.next()? else {
                return Err(self.early());
            };
            match token.kind {
                Kind::Start => {
                    depth += 1;
                    if depth != 1 || token.local() != b"Keyword" {
                        continue;
                    }
                    sample.keyword_count += 1;
                    let (mut name, mut value) = (None, None);
                    for attr in token.attrs() {
                        let (key, raw) = attr?;
                        match xml::local(key) {
                            b"name" => name = Some(raw),
                            b"value" => value = Some(raw),
                            _ => {}
                        }
                    }
                    let name = xml::decode(name.unwrap_or_default(), true, token.span.start)?;
                    let Some(field) = wanted(&name) else {
                        continue;
                    };
                    let value = xml::decode(value.unwrap_or_default(), true, token.span.start)?;
                    let text = || Some(value.trim().to_owned()).filter(|v| !v.is_empty());
                    let identity = &mut sample.identity;
                    match field {
                        Field::Fil => identity.fil = text(),
                        Field::Events => identity.events = value.trim().parse::<u64>().ok(),
                        Field::ParameterCount => file_parameters = value.trim().parse::<usize>().ok(),
                        Field::Date => identity.date = text(),
                        Field::StartTime => identity.start_time = text(),
                        Field::EndTime => identity.end_time = text(),
                        Field::Cytometer => identity.cytometer = text(),
                        Field::Plate => identity.plate = text(),
                        Field::PlateName => identity.plate_name = text(),
                        Field::Well => identity.well = text(),
                        Field::ParameterName(index) | Field::ParameterLabel(index) => {
                            if parameters.len() <= index {
                                parameters.resize(index + 1, (None, None));
                            }
                            let shared = Some(self.names.get(&value));
                            match field {
                                Field::ParameterName(_) => parameters[index].0 = shared,
                                _ => parameters[index].1 = shared,
                            }
                        }
                    }
                }
                Kind::End => {
                    if depth == 0 {
                        self.last_end = token.span.end;
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        sample.keywords_span = Some(Span {
            start,
            end: self.last_end,
        });
        sample.file_parameter_count = file_parameters.unwrap_or(parameters.len()).min(parameters.len());
        let empty = self.names.get("");
        let list: Vec<ParameterName> = parameters
            .into_iter()
            .map(|(name, label)| ParameterName {
                name: name.unwrap_or_else(|| Arc::clone(&empty)),
                label: label.unwrap_or_else(|| Arc::clone(&empty)),
            })
            .collect();
        sample.parameters = match self.parameter_lists.get(list.as_slice()) {
            Some(shared) => Arc::clone(shared),
            None => {
                let shared: Arc<[ParameterName]> = Arc::from(list);
                self.parameter_lists.insert(Arc::clone(&shared));
                shared
            }
        };
        Ok(())
    }

    /// Reads a gating tree: the content of a `Subpopulations` element whose
    /// start tag came last. Nodes go to `nodes`, parents before children,
    /// and the statistics of the root to `root_statistics`.
    fn read_populations(
        &mut self,
        open: Span,
        nodes: &mut Vec<PopulationNode>,
        root_statistics: &mut Vec<StatisticDef>,
    ) -> Result<ListSpan, WspError> {
        let mut root = ListSpan::default();
        let mut levels = vec![Level::Children(None, open)];
        while let Some(&level) = levels.last() {
            let Some(el) = self.open()? else {
                levels.pop();
                match level {
                    Level::Node(index) => {
                        let node = &mut nodes[index];
                        node.span.end = self.last_end;
                        node.spans.last = self.inner_end.max(node.spans.open.end);
                        node.spans.end = self.last_end;
                    }
                    Level::Children(Some(parent), open) => {
                        nodes[parent].spans.children = Some(self.list_span(open));
                    }
                    Level::Children(None, open) => root = self.list_span(open),
                }
                continue;
            };
            match (level, el.name.as_str()) {
                (Level::Children(parent, _), "Population" | "NotNode" | "AndNode" | "OrNode") => {
                    let kind = match el.name.as_str() {
                        "NotNode" => PopulationKind::Not(Vec::new()),
                        "AndNode" => PopulationKind::And(Vec::new()),
                        "OrNode" => PopulationKind::Or(Vec::new()),
                        _ => PopulationKind::Other("the population has no gate".into()),
                    };
                    nodes.push(PopulationNode {
                        name: el.text("name"),
                        parent,
                        kind,
                        count: count(el.attr("count")),
                        attributes: el.attrs,
                        statistics: Vec::new(),
                        span: el.span,
                        spans: NodeSpans {
                            open: el.span,
                            last: el.span.end,
                            ..NodeSpans::default()
                        },
                    });
                    levels.push(Level::Node(nodes.len() - 1));
                }
                (Level::Children(parent, _), "Statistic") => {
                    let mut def = statistic(el);
                    self.skip()?;
                    def.span.end = self.last_end;
                    match parent {
                        Some(parent) => nodes[parent].statistics.push(def),
                        None => root_statistics.push(def),
                    }
                }
                (Level::Node(index), "Gate") => {
                    let start = el.span.start;
                    let gate = self.read_node(el)?;
                    if matches!(nodes[index].kind, PopulationKind::Other(_)) {
                        nodes[index].spans.gate = Some(gate.span);
                        nodes[index].kind = match gate_of(&gate) {
                            Ok(def) => PopulationKind::Gate(def),
                            Err(why) => {
                                self.note(start, format!("gate \"{}\": {why}", nodes[index].name));
                                PopulationKind::Other(why)
                            }
                        };
                    }
                }
                (Level::Node(index), "Dependents") => {
                    let list = self.read_node(el)?;
                    nodes[index].spans.gate.get_or_insert(list.span);
                    if let PopulationKind::Not(names)
                    | PopulationKind::And(names)
                    | PopulationKind::Or(names) = &mut nodes[index].kind
                    {
                        names.extend(
                            list.children_named("Dependent")
                                .filter_map(|d| d.attr("name"))
                                .map(str::to_owned),
                        );
                    }
                }
                (Level::Node(index), "Subpopulations") if nodes[index].spans.children.is_none() => {
                    // Marks the node as having its list, so that a second
                    // one is passed over.
                    nodes[index].spans.children = Some(ListSpan::default());
                    levels.push(Level::Children(Some(index), el.span));
                }
                _ => self.skip()?,
            }
        }
        Ok(root)
    }

    fn read_groups(&mut self) -> Result<(), WspError> {
        while let Some(el) = self.open()? {
            if el.name != "GroupNode" {
                self.skip()?;
                continue;
            }
            let mut group = Group {
                name: el.text("name"),
                attributes: el.attrs,
                span: el.span,
                node: NodeSpans {
                    open: el.span,
                    ..NodeSpans::default()
                },
                ..Group::default()
            };
            while let Some(child) = self.open()? {
                match child.name.as_str() {
                    "Group" if group.members_span.is_none() => {
                        let node = self.read_node(child)?;
                        group.members_span = Some(node.span);
                        let ids = |list: &str| -> Vec<String> {
                            node.child(list)
                                .into_iter()
                                .flat_map(|l| l.children_named("SampleRef"))
                                .filter_map(|r| r.attr("sampleID"))
                                .map(str::to_owned)
                                .collect()
                        };
                        group.sample_ids = ids("SampleRefs");
                        group.manually_included = ids("ManuallyIncludedSamples");
                        group.excluded = ids("BlacklistedSamples");
                        group.criteria = node
                            .child("Criteria")
                            .into_iter()
                            .flat_map(|c| c.children_named("Criterion"))
                            .map(|c| {
                                let text = |name: &str| c.attr(name).unwrap_or_default().to_owned();
                                Criterion {
                                    connector: text("connector"),
                                    keyword: text("keyword"),
                                    function: text("function"),
                                    value: text("value"),
                                }
                            })
                            .collect();
                        group.settings = node.attributes;
                    }
                    "Subpopulations" if group.node.children.is_none() => {
                        group.node.children = Some(self.read_populations(
                            child.span,
                            &mut group.populations,
                            &mut group.statistics,
                        )?);
                    }
                    _ => self.skip()?,
                }
            }
            group.span.end = self.last_end;
            group.node.last = self.inner_end.max(group.node.open.end);
            group.node.end = self.last_end;
            self.ws.groups.push(group);
        }
        Ok(())
    }
}

fn cytometer(node: &XmlNode) -> Cytometer {
    let text = |name: &str| node.attr(name).unwrap_or_default().to_owned();
    let number = |name: &str, default: f64| node.number(name).unwrap_or(default);
    Cytometer {
        name: text("name"),
        cyt: text("cyt"),
        linear_rescale: number("linearRescale", 1.0),
        log_rescale: number("logRescale", 1.0),
        linear_min: number("linMin", 0.0),
        linear_max: number("linMax", 0.0),
        log_min: number("logMin", 0.0),
        log_max: number("logMax", 0.0),
        linear_from_keywords: node.attr("linFromKW") == Some("1"),
        log_from_keywords: node.attr("logFromKW") == Some("1"),
        transform_type: text("transformType"),
        node: node.clone(),
    }
}

fn statistic(el: Open) -> StatisticDef {
    StatisticDef {
        name: el.text("name"),
        parameter: el.text("id"),
        ancestor: el.text("ancestor"),
        percent: el.attr("percent").and_then(parse_number),
        value: el.attr("value").and_then(parse_number).filter(|v| !v.is_nan()),
        span: el.span,
        attributes: el.attrs,
    }
}

/// Turns a `Gate` element into a gate, or says why it cannot.
fn gate_of(gate: &XmlNode) -> Result<GateDef, String> {
    let shape = gate.children.first().ok_or("the gate element is empty")?;
    let element = shape.local_name();
    let dimensions: Vec<GateDimension> = shape
        .children_named("dimension")
        .map(|d| GateDimension {
            parameter: d
                .child("fcs-dimension")
                .and_then(|f| f.attr("name"))
                .unwrap_or_default()
                .to_owned(),
            min: d.number("min"),
            max: d.number("max"),
        })
        .collect();
    let point = |node: &XmlNode| -> Result<[f64; 2], String> {
        let mut values = node.children_named("coordinate").map(|c| c.number("value"));
        match (values.next().flatten(), values.next().flatten()) {
            (Some(x), Some(y)) => Ok([x, y]),
            _ => Err(format!("a point of the {element} lacks a coordinate")),
        }
    };
    let points = |parent: Option<&XmlNode>, name: &str| -> Result<Vec<[f64; 2]>, String> {
        parent
            .into_iter()
            .flat_map(|p| p.children_named(name))
            .map(point)
            .collect()
    };
    let axes = || match dimensions.as_slice() {
        [x, y] => Ok((x.parameter.clone(), y.parameter.clone())),
        other => Err(format!("the {element} has {} dimensions, not 2", other.len())),
    };
    let shape_def = match element {
        "PolygonGate" => {
            let (x, y) = axes()?;
            let vertices = points(Some(shape), "vertex")?;
            GateShape::Polygon { x, y, vertices }
        }
        "RectangleGate" => GateShape::Rectangle { dimensions },
        "EllipsoidGate" => {
            let (x, y) = axes()?;
            // CytoML and FlowKit read the foci as `gating:vertex` elements;
            // `gating:focus` is accepted as well.
            let mut foci = points(shape.child("foci"), "vertex")?;
            if foci.is_empty() {
                foci = points(shape.child("foci"), "focus")?;
            }
            let [first, second] = foci.as_slice() else {
                return Err(format!("the ellipse has {} foci, not 2", foci.len()));
            };
            GateShape::Ellipse {
                x,
                y,
                foci: [*first, *second],
                edge: points(shape.child("edge"), "vertex")?,
                distance: shape.number("distance").ok_or("the ellipse has no distance")?,
            }
        }
        other => GateShape::Other {
            element: other.to_owned(),
        },
    };
    Ok(GateDef {
        id: gate.attr("id").map(str::to_owned),
        parent_id: gate.attr("parent_id").map(str::to_owned),
        shape: shape_def,
        events_inside: shape.attr("eventsInside") != Some("0"),
        resolution: shape
            .attr("gateResolution")
            .and_then(|r| r.trim().parse::<u32>().ok()),
        attributes: shape.attributes.clone(),
    })
}
