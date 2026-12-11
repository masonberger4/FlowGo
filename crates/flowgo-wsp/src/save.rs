//! Saving a workspace so that FlowJo opens it.
//!
//! [`save`] writes an edited copy of a workspace that was read from a file.
//! It compares the edited [`Workspace`] with the one that was read and
//! replaces only the elements that differ. Every other byte is copied from
//! the file FlowJo wrote, so layouts, tables, plot settings and whatever
//! FlowGo does not model go back untouched. Its documentation says how an
//! edit is recognised.
//!
//! [`write_new`] writes a workspace that was made in FlowGo, with no file
//! behind it.
//!
//! # What FlowJo has not confirmed
//!
//! FlowJo is not here to open what this writes. The style of every element
//! is copied from files FlowJo 10.10.1 wrote, and writing the gates,
//! statistics, scales and group lists of those files from the model gives
//! back the same bytes. Rectangle and ellipse gates, boolean nodes and
//! matrices follow open-source readers of the format, since no file on
//! hand holds one written by FlowJo.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};

use crate::error::WspError;
use crate::model::{
    Group, ListSpan, NodeSpans, PopulationKind, PopulationNode, Sample, Section, Span, StatisticDef,
    Workspace, XmlNode,
};
use crate::rewrite::{Edit, rewrite};
use crate::write::{self, Ids, Tree, line};

/// The depth of the lists and of the elements in them, counted from the
/// `Workspace` element.
const LIST: usize = 1;
const ITEM: usize = 2;

/// What [`save`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveReport {
    /// How many places of the file were replaced, added to or removed.
    pub edits: usize,
    /// What could not be written, such as a gate of a shape FlowGo has no
    /// rule for. Whatever the file held there is kept.
    pub notes: Vec<String>,
}

/// Writes `edited` over the file `original` was read from, replacing only
/// what differs between the two.
///
/// `source` is the workspace file `original` was read from, and `keywords`
/// gives the FCS keywords of a sample that is new, as FlowJo copies them
/// into the workspace. A sample's [`keyword_edits`](Sample::keyword_edits)
/// are written over the keywords the file holds for it. With nothing
/// edited the copy is identical.
///
/// # How an edit is recognised
///
/// Every part of the model carries the span of the file it was read from,
/// and that span is its identity. To edit, clone the workspace that was
/// read and change the clone: keep the spans of what is kept, and leave
/// the span of anything new empty (`Span::default()`).
///
/// * A sample, group, population, statistic or axis scale whose span is in
///   the file is compared with what was read, and written again only if it
///   differs. Its start tag, its gate and each of its statistics are
///   separate elements: a new count replaces the start tag, a moved corner
///   the `Gate`.
/// * One with an empty span is new, and is added at the end of its list.
/// * One that is no longer there is removed. Removing a sample does not
///   take it out of the groups: edit [`Group::sample_ids`] as well.
/// * A population that changed parent is removed and written as new under
///   its new parent, which loses the plot settings FlowJo kept for it.
/// * A matrix is written to the workspace's list when it is
///   [listed](crate::Matrix::listed), and on every sample that points to
///   it.
/// * A section kept whole ([`Workspace::sections`]) is written again from
///   its element when the element differs, which is how a table or a
///   layout is edited.
///
/// In a list of populations a parent comes before its children. A gate
/// without an id gets one no other gate of the workspace has, and a new
/// gate under another names it as its parent.
pub fn save<R: Read + Seek, W: Write>(
    source: &mut R,
    original: &Workspace,
    edited: &Workspace,
    keywords: impl FnMut(&Sample) -> Vec<(String, String)>,
    out: &mut W,
) -> Result<SaveReport, WspError> {
    let (mut edits, mut notes) = edits(original, edited, keywords);
    edits.extend(keyword_edits(source, original, edited, &mut notes)?);
    for edit in &mut edits {
        if edit.replacement.is_empty() && !edit.span.is_empty() {
            edit.span.start = line_start(source, edit.span.start)?;
        }
    }
    rewrite(source, original.source_len, &edits, out)?;
    Ok(SaveReport {
        edits: edits.len(),
        notes,
    })
}

/// The edits that turn the file `original` was read from into `edited`, for
/// [`rewrite`], and what could not be written.
pub fn edits(
    original: &Workspace,
    edited: &Workspace,
    keywords: impl FnMut(&Sample) -> Vec<(String, String)>,
) -> (Vec<Edit>, Vec<String>) {
    let mut ids = Ids::default();
    for nodes in trees(original).chain(trees(edited)) {
        ids.taken
            .extend(nodes.iter().filter_map(gate_id).map(str::to_owned));
    }
    let mut differ = Differ {
        edits: Vec::new(),
        notes: Vec::new(),
        ids,
    };
    differ.workspace(original, edited, keywords);
    (differ.edits, differ.notes)
}

/// The edits that write the [keyword edits](Sample::keyword_edits) of each
/// sample still in the file over its copied keywords, read from `source`.
fn keyword_edits<R: Read + Seek>(
    source: &mut R,
    original: &Workspace,
    edited: &Workspace,
    notes: &mut Vec<String>,
) -> Result<Vec<Edit>, WspError> {
    let known = by_span(&original.samples, |s| s.span);
    let mut done = HashSet::new();
    let mut out = Vec::new();
    for sample in &edited.samples {
        if sample.keyword_edits.is_empty() {
            continue;
        }
        let Some(&index) = known.get(&sample.span) else {
            continue;
        };
        if !done.insert(index) {
            continue;
        }
        let before = &original.samples[index];
        let Some(span) = before.keywords_span else {
            notes.push(format!(
                "sample {}: the file has no Keywords for it, so its edited keywords were left out",
                sample.id
            ));
            continue;
        };
        let mut keywords: Vec<(String, String)> = Vec::with_capacity(before.keyword_count);
        crate::read::read_keywords(source, before, |name, value| {
            keywords.push((name.to_owned(), value.to_owned()));
        })?;
        for (name, value) in &sample.keyword_edits {
            match keywords
                .iter_mut()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
            {
                Some(found) => found.1.clone_from(value),
                None => keywords.push((name.clone(), value.clone())),
            }
        }
        let mut element = String::new();
        keywords_element(&mut element, ITEM + 1, &keywords);
        out.push(Edit {
            span,
            replacement: in_place(element),
        });
    }
    Ok(out)
}

/// A `Keywords` element at `depth`, on its own line.
fn keywords_element(out: &mut String, depth: usize, keywords: &[(String, String)]) {
    line(out, depth);
    write::tag::<&str, &str>(out, "Keywords", &[], keywords.is_empty());
    if !keywords.is_empty() {
        for (name, value) in keywords {
            line(out, depth + 1);
            write::tag(out, "Keyword", &[("name", name), ("value", value)], true);
        }
        line(out, depth);
        write::end(out, "Keywords");
    }
}

/// Where the white space before `at` begins, back to and including the
/// line break, so that a removed element does not leave an empty line.
fn line_start<R: Read + Seek>(source: &mut R, at: u64) -> Result<u64, WspError> {
    let mut start = at;
    let mut buffer = [0u8; 256];
    while start > 0 {
        let from = start.saturating_sub(buffer.len() as u64);
        let chunk = &mut buffer[..(start - from) as usize];
        source.seek(SeekFrom::Start(from))?;
        source.read_exact(chunk)?;
        for &byte in chunk.iter().rev() {
            match byte {
                b' ' | b'\t' => start -= 1,
                b'\n' => return Ok(start - 1),
                _ => return Ok(at),
            }
        }
    }
    Ok(at)
}

fn trees(workspace: &Workspace) -> impl Iterator<Item = &[PopulationNode]> {
    workspace
        .groups
        .iter()
        .map(|g| g.populations.as_slice())
        .chain(workspace.samples.iter().map(|s| s.populations.as_slice()))
}

fn gate_id(node: &PopulationNode) -> Option<&str> {
    match &node.kind {
        PopulationKind::Gate(gate) => gate.id.as_deref(),
        _ => None,
    }
}

/// The items of `list` that are in the file, by span. An item whose span
/// another has already claimed is new.
fn by_span<T>(list: &[T], span: impl Fn(&T) -> Span) -> HashMap<Span, usize> {
    let mut found = HashMap::new();
    for (index, item) in list.iter().enumerate() {
        if !span(item).is_empty() {
            found.entry(span(item)).or_insert(index);
        }
    }
    found
}

/// The text of a fragment without the line break and indent it starts
/// with, for putting in the place of an element.
fn in_place(fragment: String) -> Vec<u8> {
    fragment.trim_start().as_bytes().to_vec()
}

struct Differ {
    edits: Vec<Edit>,
    notes: Vec<String>,
    ids: Ids,
}

impl Differ {
    fn replace(&mut self, span: Span, fragment: String) {
        self.edits.push(Edit {
            span,
            replacement: in_place(fragment),
        });
    }

    fn remove(&mut self, span: Span) {
        self.edits.push(Edit {
            span,
            replacement: Vec::new(),
        });
    }

    fn insert_at(&mut self, at: u64, fragment: String) {
        if !fragment.is_empty() {
            self.edits.push(Edit {
                span: Span { start: at, end: at },
                replacement: fragment.into_bytes(),
            });
        }
    }

    /// Adds `body`, elements each on its own line, to the list element
    /// `name` at `depth`. A list written as an empty tag is opened; one
    /// that is not in the file is made at `otherwise`.
    fn add(&mut self, list: Option<ListSpan>, otherwise: u64, name: &str, depth: usize, body: String) {
        if body.is_empty() {
            return;
        }
        let whole = |mut out: String| {
            out.push('<');
            out.push_str(name);
            out.push('>');
            out.push_str(&body);
            line(&mut out, depth);
            write::end(&mut out, name);
            out
        };
        match list {
            Some(list) if list.is_empty_tag() => self.edits.push(Edit {
                span: list.span,
                replacement: whole(String::new()).into_bytes(),
            }),
            Some(list) => self.insert_at(list.last, body),
            None => {
                let mut out = String::new();
                line(&mut out, depth);
                self.insert_at(otherwise, whole(out));
            }
        }
    }

    /// Compares two lists of elements that sit side by side in the file.
    /// Changed ones are replaced, missing ones removed, and the new ones
    /// are returned for the caller to add.
    fn list<'n, T: PartialEq>(
        &mut self,
        old: &[T],
        new: &'n [T],
        span: impl Fn(&T) -> Span,
        render: impl Fn(&mut String, &T),
    ) -> Vec<&'n T> {
        let known = by_span(old, &span);
        let mut kept = HashSet::new();
        let mut added = Vec::new();
        for item in new {
            match known.get(&span(item)) {
                Some(&index) if kept.insert(index) => {
                    if *item != old[index] {
                        let mut out = String::new();
                        render(&mut out, item);
                        self.replace(span(item), out);
                    }
                }
                _ => added.push(item),
            }
        }
        for (index, item) in old.iter().enumerate() {
            if !kept.contains(&index) && !span(item).is_empty() {
                self.remove(span(item));
            }
        }
        added
    }

    fn workspace(
        &mut self,
        old: &Workspace,
        new: &Workspace,
        mut keywords: impl FnMut(&Sample) -> Vec<(String, String)>,
    ) {
        if new.attributes != old.attributes && !old.open_span.is_empty() {
            let mut out = String::new();
            write::tag(&mut out, "Workspace", &new.attributes, false);
            self.replace(old.open_span, out);
        }
        self.sections(old, new);
        self.matrices(old, new);

        // Groups.
        let known = by_span(&old.groups, |g| g.span);
        let mut kept = HashSet::new();
        let mut body = String::new();
        for group in &new.groups {
            match known.get(&group.span) {
                Some(&index) if kept.insert(index) => self.group(&old.groups[index], group),
                _ => self.new_group(&mut body, group),
            }
        }
        for (index, group) in old.groups.iter().enumerate() {
            if !kept.contains(&index) {
                self.remove(group.span);
            }
        }
        self.add_to_section(old.groups_list, "Groups", body);

        // Samples.
        let known = by_span(&old.samples, |s| s.span);
        let mut kept = HashSet::new();
        let mut body = String::new();
        for sample in &new.samples {
            match known.get(&sample.span) {
                Some(&index) if kept.insert(index) => self.sample(old, &old.samples[index], new, sample),
                _ => new_sample(&mut body, &mut self.ids, new, sample, keywords(sample)),
            }
        }
        for (index, sample) in old.samples.iter().enumerate() {
            if !kept.contains(&index) {
                self.remove(sample.span);
            }
        }
        self.add_to_section(old.samples_list, "SampleList", body);
    }

    fn add_to_section(&mut self, list: Option<ListSpan>, name: &str, body: String) {
        if list.is_some() {
            self.add(list, 0, name, LIST, body);
        } else if !body.is_empty() {
            self.notes.push(format!(
                "the file has no <{name}> to add to, so what is new there was left out"
            ));
        }
    }

    /// The sections kept whole. One whose element was changed is written
    /// again only where it differs ([`Differ::element`]). A section that
    /// is not in the file (its span is empty) is new, and goes after the
    /// section before it in the list.
    fn sections(&mut self, old: &Workspace, new: &Workspace) {
        let known = by_span(&old.sections, |s| s.span);
        let mut after: Option<u64> = None;
        for section in &new.sections {
            let before = known.get(&section.span).map(|&index| &old.sections[index]);
            if let Some(before) = before {
                after = Some(before.span.end);
            }
            let Some(node) = &section.node else { continue };
            match (before, after) {
                (Some(before), _) => match &before.node {
                    Some(held) => self.element(held, node, LIST),
                    None => self.notes.push(format!(
                        "<{}> is not a section FlowGo keeps whole and was left as it is",
                        section.name
                    )),
                },
                (None, Some(at)) if section.span.is_empty() => {
                    let mut out = String::new();
                    write::node(&mut out, LIST, node);
                    self.insert_at(at, out);
                }
                _ => self.notes.push(format!(
                    "<{}> is not a section of the file and was left out",
                    section.name
                )),
            }
        }
    }

    /// Brings an element kept whole up to date, writing as little as
    /// possible, so that what was not changed inside it stays exactly as
    /// FlowJo wrote it.
    ///
    /// A child with the span of a child in the file is that child, and is
    /// compared in turn; one without is new and is put after the child
    /// before it; a child of the file that is gone is removed. When the
    /// attributes differ the start tag alone is written again. Where that
    /// cannot be done (text changed, children in another order, no child
    /// left to tell where the others go) the whole element is written
    /// again.
    fn element(&mut self, old: &XmlNode, new: &XmlNode, depth: usize) {
        if old == new {
            return;
        }
        if !self.children(old, new, depth) {
            let mut out = String::new();
            write::node(&mut out, depth, new);
            self.replace(old.span, out);
        }
    }

    /// The edits for [`Differ::element`] when the element can be changed
    /// in place. `false`, and no edit, when it has to be written whole.
    fn children(&mut self, old: &XmlNode, new: &XmlNode, depth: usize) -> bool {
        let plain = old.name == new.name && old.text.is_empty() && new.text.is_empty();
        if !plain || old.children.is_empty() || new.children.is_empty() {
            return false;
        }
        let known = by_span(&old.children, |child| child.span);
        let mut places: Vec<Option<usize>> = Vec::with_capacity(new.children.len());
        let mut last = None;
        for child in &new.children {
            let place = known.get(&child.span).copied();
            if let Some(place) = place {
                if last.is_some_and(|last| place <= last) {
                    return false;
                }
                last = Some(place);
            }
            places.push(place);
        }
        if last.is_none() {
            return false;
        }
        if old.attributes != new.attributes {
            let open = Span {
                start: old.span.start,
                end: old.open_end,
            };
            if open.is_empty() || open.end > old.children[0].span.start {
                return false;
            }
            let mut out = String::new();
            write::tag(&mut out, &new.name, &new.attributes, false);
            self.edits.push(Edit {
                span: open,
                replacement: out.into_bytes(),
            });
        }
        for (place, child) in old.children.iter().enumerate() {
            if !places.contains(&Some(place)) {
                self.remove(child.span);
            }
        }
        // New children wait for the child they follow; the ones before
        // the first child that stays go in front of it.
        let mut waiting = String::new();
        let mut anchor: Option<&XmlNode> = None;
        for (child, place) in new.children.iter().zip(&places) {
            match place {
                Some(place) => {
                    let held = &old.children[*place];
                    match anchor {
                        Some(anchor) => self.insert_at(anchor.span.end, std::mem::take(&mut waiting)),
                        None if !waiting.is_empty() => {
                            let mut front = std::mem::take(&mut waiting).trim_start().to_owned();
                            line(&mut front, depth + 1);
                            self.insert_at(held.span.start, front);
                        }
                        None => {}
                    }
                    self.element(held, child, depth + 1);
                    anchor = Some(held);
                }
                None => write::node(&mut waiting, depth + 1, child),
            }
        }
        if let Some(anchor) = anchor {
            self.insert_at(anchor.span.end, waiting);
        }
        true
    }

    /// The workspace's own list of matrices. The copy on each sample is
    /// written with the sample.
    fn matrices(&mut self, old: &Workspace, new: &Workspace) {
        let inside = |span: Span| {
            old.matrices_list
                .is_some_and(|list| span.start >= list.span.start && span.end <= list.span.end)
        };
        let listed = |workspace: &Workspace| -> Vec<usize> {
            (0..workspace.matrices.len())
                .filter(|&i| workspace.matrices[i].listed)
                .collect()
        };
        let known: HashMap<Span, usize> = listed(old)
            .into_iter()
            .filter(|&i| inside(old.matrices[i].span) && !old.matrices[i].span.is_empty())
            .map(|i| (old.matrices[i].span, i))
            .collect();
        let mut kept = HashSet::new();
        let mut body = String::new();
        for index in listed(new) {
            let matrix = &new.matrices[index];
            match known.get(&matrix.span) {
                Some(&before) if kept.insert(before) => {
                    if matrix.matrix != old.matrices[before].matrix {
                        let mut out = String::new();
                        write::matrix(&mut out, ITEM, &matrix.matrix);
                        self.replace(matrix.span, out);
                    }
                }
                _ => write::matrix(&mut body, ITEM, &matrix.matrix),
            }
        }
        for (span, index) in &known {
            if !kept.contains(index) {
                self.remove(*span);
            }
        }
        self.add_to_section(old.matrices_list, "Matrices", body);
    }

    fn group(&mut self, old: &Group, new: &Group) {
        let renamed = new.name != old.name || new.attributes != old.attributes;
        let members_changed = new.name != old.name
            || new.settings != old.settings
            || new.criteria != old.criteria
            || new.sample_ids != old.sample_ids
            || new.manually_included != old.manually_included
            || new.excluded != old.excluded;
        let mut after = String::new();
        if members_changed {
            let mut out = String::new();
            write::members(&mut out, ITEM + 1, new);
            match old.members_span {
                Some(span) => self.replace(span, out),
                None => after = out,
            }
        }
        let open = |empty: bool| {
            let mut out = String::new();
            write::group_open(&mut out, new, empty);
            out
        };
        let tree = Tree::new(&new.populations, &mut self.ids, own(&old.populations));
        self.root(
            Root {
                spans: old.node,
                depth: ITEM,
                name: "GroupNode",
                open_changed: renamed,
                open: &open,
                after,
            },
            (&old.populations, &old.statistics),
            &tree,
            &new.statistics,
        );
    }

    fn new_group(&mut self, out: &mut String, group: &Group) {
        let tree = Tree::new(&group.populations, &mut self.ids, |_| false);
        write_group(out, &tree, group);
    }

    fn sample(&mut self, old_ws: &Workspace, old: &Sample, new_ws: &Workspace, new: &Sample) {
        if new.uri != old.uri || new.id != old.id {
            let mut out = String::new();
            write::data_set(&mut out, ITEM + 1, new);
            match old.dataset_span {
                Some(span) => self.replace(span, out),
                None => self.notes.push(format!(
                    "sample {}: the file has no DataSet for it, so its new address was left out",
                    new.id
                )),
            }
        }

        let before = old_ws.matrix_of(old);
        let now = new_ws.matrix_of(new);
        if before != now {
            let mut out = String::new();
            if let Some(matrix) = now {
                write::matrix(&mut out, ITEM + 1, matrix);
            }
            match (old.matrix_span, now) {
                (Some(span), Some(_)) => self.replace(span, out),
                (Some(span), None) => self.remove(span),
                (None, None) => {}
                (None, Some(_)) => match (old.dataset_span, old.transforms_list) {
                    (Some(data), _) => self.insert_at(data.end, out),
                    (None, Some(list)) => {
                        // Before the scales, followed by the line break
                        // and indent that the scales had.
                        let indent = " ".repeat(1 + 2 * (ITEM + 1));
                        self.insert_at(list.span.start, format!("{}\n{indent}", out.trim_start()));
                    }
                    (None, None) => self
                        .notes
                        .push(format!("sample {}: the file has no place for its matrix", new.id)),
                },
            }
        }

        let added = self.list(
            &old.transforms,
            &new.transforms,
            |t| t.span,
            |out, t| write::transform(out, ITEM + 2, t),
        );
        let mut body = String::new();
        for transform in added {
            write::transform(&mut body, ITEM + 2, transform);
        }
        let otherwise = old.matrix_span.or(old.dataset_span).map(|s| s.end);
        match (old.transforms_list, otherwise) {
            (None, None) if !body.is_empty() => self
                .notes
                .push(format!("sample {}: no place for its axis scales", new.id)),
            (list, otherwise) => self.add(
                list,
                otherwise.unwrap_or_default(),
                "Transformations",
                ITEM + 1,
                body,
            ),
        }

        let renamed = new.name != old.name
            || new.id != old.id
            || new.event_count != old.event_count
            || new.attributes != old.attributes;
        let open = |empty: bool| {
            let mut out = String::new();
            write::sample_open(&mut out, new, empty);
            out
        };
        if old.node.open.is_empty() {
            self.notes.push(format!(
                "sample {}: the file has no SampleNode for it, so its gates were left out",
                new.id
            ));
            return;
        }
        let mut tree = Tree::new(&new.populations, &mut self.ids, own(&old.populations));
        tree.root_axes = root_axes(new);
        self.root(
            Root {
                spans: old.node,
                depth: ITEM + 1,
                name: "SampleNode",
                open_changed: renamed,
                open: &open,
                after: String::new(),
            },
            (&old.populations, &old.statistics),
            &tree,
            &new.statistics,
        );
    }

    /// Compares the gating tree under a sample or a group.
    fn root(
        &mut self,
        root: Root<'_>,
        (old, old_statistics): (&[PopulationNode], &[StatisticDef]),
        tree: &Tree<'_>,
        statistics: &[StatisticDef],
    ) {
        let new = tree.nodes;
        // Which node of the file each node still is, if any: same span,
        // same element and still under the same parent.
        let known = by_span(old, |n| n.span);
        let mut claimed = HashSet::new();
        let mut origin: Vec<Option<usize>> = Vec::with_capacity(new.len());
        let mut depth: Vec<usize> = Vec::with_capacity(new.len());
        for (index, node) in new.iter().enumerate() {
            let parent = node.parent.filter(|&p| p < index);
            depth.push(parent.map_or(root.depth + 2, |p| depth[p] + 2));
            let found = known.get(&node.span).copied().filter(|&before| {
                let same_parent = match (parent, old[before].parent) {
                    (None, None) => true,
                    (Some(p), Some(q)) => origin[p] == Some(q),
                    _ => false,
                };
                same_parent
                    && write::population_element(&node.kind) == write::population_element(&old[before].kind)
                    && !claimed.contains(&before)
            });
            claimed.extend(found);
            origin.push(found);
        }
        for (before, node) in old.iter().enumerate() {
            let parent_kept = node.parent.is_none_or(|p| claimed.contains(&p));
            if !claimed.contains(&before) && parent_kept {
                self.remove(node.span);
            }
        }

        // The root's own statistics and new populations.
        let added = self.list(
            old_statistics,
            statistics,
            |s| s.span,
            |out, s| write::statistic(out, root.depth + 2, s),
        );
        let fresh: Vec<usize> = tree
            .children(None)
            .iter()
            .copied()
            .filter(|&child| origin[child].is_none())
            .collect();
        let mut body = String::new();
        tree.list(&mut body, root.depth + 2, &added, &fresh);
        if root.spans.is_empty_tag() {
            if !body.is_empty() || !root.after.is_empty() {
                let mut out = (root.open)(false);
                if !body.is_empty() {
                    line(&mut out, root.depth + 1);
                    out.push_str("<Subpopulations>");
                    out.push_str(&body);
                    line(&mut out, root.depth + 1);
                    out.push_str("</Subpopulations>");
                }
                out.push_str(&root.after);
                line(&mut out, root.depth);
                write::end(&mut out, root.name);
                self.replace(root.spans.open, out);
            } else if root.open_changed {
                self.replace(root.spans.open, (root.open)(true));
            }
        } else {
            if root.open_changed {
                self.replace(root.spans.open, (root.open)(false));
            }
            self.add(
                root.spans.children,
                root.spans.last,
                "Subpopulations",
                root.depth + 1,
                body,
            );
            self.insert_at(root.spans.last, root.after);
        }

        for index in 0..new.len() {
            let Some(before) = origin[index] else { continue };
            self.population(&old[before], tree, index, depth[index], &origin);
        }
    }

    /// Compares a population with what it was in the file.
    fn population(
        &mut self,
        old: &PopulationNode,
        tree: &Tree<'_>,
        index: usize,
        depth: usize,
        origin: &[Option<usize>],
    ) {
        let new = &tree.nodes[index];
        let fresh: Vec<usize> = tree
            .children(Some(index))
            .iter()
            .copied()
            .filter(|&child| origin[child].is_none())
            .collect();
        let open_changed = new.name != old.name || new.count != old.count || new.attributes != old.attributes;
        if old.spans.is_empty_tag() {
            // Nothing is inside it to keep.
            if open_changed || new.kind != old.kind || !new.statistics.is_empty() || !fresh.is_empty() {
                let mut out = String::new();
                tree.population(&mut out, depth, index);
                self.replace(old.span, out);
            }
            return;
        }
        if open_changed {
            let mut out = String::new();
            write::population_open(&mut out, new, false);
            self.replace(old.spans.open, out);
        }
        if new.kind != old.kind {
            let mut out = String::new();
            if write::selector(&mut out, depth + 1, tree, index) {
                match old.spans.gate {
                    Some(span) => self.replace(span, out),
                    None => self.insert_at(old.spans.open.end, out),
                }
            } else {
                self.notes.push(format!(
                    "population \"{}\": FlowGo cannot write its gate, so the file's was kept",
                    new.name
                ));
            }
        }
        let added = self.list(
            &old.statistics,
            &new.statistics,
            |s| s.span,
            |out, s| write::statistic(out, depth + 2, s),
        );
        let mut body = String::new();
        tree.list(&mut body, depth + 2, &added, &fresh);
        self.add(
            old.spans.children,
            old.spans.last,
            "Subpopulations",
            depth + 1,
            body,
        );
    }
}

/// The element that holds a gating tree: a `SampleNode` or a `GroupNode`.
struct Root<'a> {
    spans: NodeSpans,
    depth: usize,
    name: &'a str,
    open_changed: bool,
    /// Writes its start tag, or with `true` the whole element empty.
    open: &'a dyn Fn(bool) -> String,
    /// What to add after its last child.
    after: String,
}

/// Says whether a node has its gate id in the file already.
fn own(old: &[PopulationNode]) -> impl Fn(&PopulationNode) -> bool + '_ {
    let known = by_span(old, |n| n.span);
    move |node| {
        known
            .get(&node.span)
            .is_some_and(|&before| gate_id(&old[before]).is_some() && gate_id(&old[before]) == gate_id(node))
    }
}

/// The parameters FlowJo plots first for a sample.
fn root_axes(sample: &Sample) -> (String, String) {
    let name = |index: usize| {
        sample
            .parameters
            .get(index)
            .map(|p| p.name.to_string())
            .unwrap_or_default()
    };
    (name(0), name(1))
}

fn write_group(out: &mut String, tree: &Tree<'_>, group: &Group) {
    line(out, ITEM);
    write::group_open(out, group, false);
    // FlowJo names no axes on the plot of a group.
    write::graph(out, ITEM + 1, "", "");
    let top = tree.children(None);
    if !group.statistics.is_empty() || !top.is_empty() {
        let statistics: Vec<&StatisticDef> = group.statistics.iter().collect();
        tree.subpopulations(out, ITEM + 1, &statistics, top);
    }
    write::members(out, ITEM + 1, group);
    line(out, ITEM);
    write::end(out, "GroupNode");
}

/// Writes a `Sample` element whole.
fn new_sample(
    out: &mut String,
    ids: &mut Ids,
    workspace: &Workspace,
    sample: &Sample,
    keywords: Vec<(String, String)>,
) {
    let inner = ITEM + 1;
    line(out, ITEM);
    out.push_str("<Sample>");
    write::data_set(out, inner, sample);
    if let Some(matrix) = workspace.matrix_of(sample) {
        write::matrix(out, inner, matrix);
    }
    line(out, inner);
    write::tag::<&str, &str>(out, "Transformations", &[], sample.transforms.is_empty());
    if !sample.transforms.is_empty() {
        for transform in &sample.transforms {
            write::transform(out, inner + 1, transform);
        }
        line(out, inner);
        write::end(out, "Transformations");
    }
    keywords_element(out, inner, &keywords);
    let mut tree = Tree::new(&sample.populations, ids, |_| false);
    tree.root_axes = root_axes(sample);
    line(out, inner);
    write::sample_open(out, sample, false);
    tree.graph(out, inner + 1, None);
    let top = tree.children(None);
    if !sample.statistics.is_empty() || !top.is_empty() {
        let statistics: Vec<&StatisticDef> = sample.statistics.iter().collect();
        tree.subpopulations(out, inner + 1, &statistics, top);
    }
    line(out, inner);
    write::end(out, "SampleNode");
    line(out, ITEM);
    out.push_str("</Sample>");
}

/// The attributes FlowJo 10.10.1 gives a workspace.
fn workspace_attributes() -> Vec<(String, String)> {
    const ISAC: &str = "http://www.isac-net.org/std/Gating-ML/v2.0";
    [
        ("version", "20.0".to_owned()),
        ("flowJoVersion", "10.10.1".to_owned()),
        ("drawRowBorders", "1".to_owned()),
        ("drawColumnBorders", "1".to_owned()),
        ("hideCompNodes", "1".to_owned()),
        ("curGroup", "All Samples".to_owned()),
        ("groupPaneHeight", "-1".to_owned()),
        (
            "xmlns:xsi",
            "http://www.w3.org/2001/XMLSchema-instance".to_owned(),
        ),
        ("xmlns:gating", format!("{ISAC}/gating")),
        ("xmlns:transforms", format!("{ISAC}/transformations")),
        ("xmlns:data-type", format!("{ISAC}/datatypes")),
        (
            "xsi:schemaLocation",
            format!(
                "{ISAC}/gating {ISAC}/gating/Gating-ML.v2.0.xsd {ISAC}/transformations \
                 {ISAC}/gating/Transformations.v2.0.xsd {ISAC}/datatypes {ISAC}/gating/DataTypes.v2.0.xsd "
            ),
        ),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect()
}

fn leaf(name: &str, attributes: &[(&str, &str)]) -> XmlNode {
    XmlNode {
        name: name.to_owned(),
        attributes: attributes
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
        ..XmlNode::default()
    }
}

/// The sections FlowJo writes at the top of a workspace nobody changed the
/// look of: the window, the text style and the three columns of the sample
/// list.
fn default_head() -> Vec<XmlNode> {
    let column = |width: &str, key: &str| XmlNode {
        children: vec![leaf("Property", &[("key", key)])],
        ..leaf("TColumn", &[("width", width)])
    };
    vec![
        leaf(
            "WindowPosition",
            &[
                ("x", "0"),
                ("y", "0"),
                ("width", "700"),
                ("height", "600"),
                ("displayed", "1"),
                ("panelState", ""),
            ],
        ),
        leaf(
            "TextTraits",
            &[
                ("font", "SansSerif"),
                ("size", "11"),
                ("name", ""),
                ("style", "plain"),
                ("color", "#000000"),
                ("background", "#00ffffff"),
                ("just", "left"),
            ],
        ),
        XmlNode {
            children: vec![
                column("328", "fj.appnode.prop.name"),
                column("168", "fj.appnode.prop.statistic"),
                column("167", "fj.appnode.prop.ncells"),
            ],
            ..leaf("Columns", &[])
        },
    ]
}

/// The group every FlowJo workspace has, holding every sample.
fn all_samples(workspace: &Workspace) -> Group {
    let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    };
    Group {
        name: "All Samples".into(),
        settings: pairs(&[
            ("name", "All Samples"),
            ("live", "1"),
            ("role", "ws.group.dlog.test"),
            ("key", ""),
            ("synchronized", "0"),
            ("foreground", "#000000"),
            ("fontStyle", "bold"),
        ]),
        sample_ids: workspace.samples.iter().map(|s| s.id.clone()).collect(),
        ..Group::default()
    }
}

/// Writes a workspace whole, from the model alone: one made in FlowGo, or
/// one read from a file and written again without the file.
///
/// `keywords` gives the FCS keywords of each sample, which FlowJo copies
/// into its workspaces. Sections kept as elements
/// ([`Workspace::sections`]) are written from the elements, in their order;
/// a workspace with none gets the sections FlowJo starts a new workspace
/// with. A section that is in no file (its span is empty) is new: it is
/// written after the sample list, where FlowJo keeps its editors, which is
/// how a workspace made in FlowGo gets its layouts. A workspace without
/// FlowJo's "All Samples" group gets it, first.
pub fn write_new<W: Write>(
    workspace: &Workspace,
    mut keywords: impl FnMut(&Sample) -> Vec<(String, String)>,
    out: &mut W,
) -> Result<(), WspError> {
    let mut ids = Ids::default();
    let mut text = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r");
    line(&mut text, 0);
    if workspace.attributes.is_empty() {
        write::tag(&mut text, "Workspace", &workspace_attributes(), false);
    } else {
        write::tag(&mut text, "Workspace", &workspace.attributes, false);
    }

    // FlowJo expects its "All Samples" group, first.
    let mut made = Vec::new();
    let groups = if workspace.groups.iter().any(|group| group.name == "All Samples") {
        &workspace.groups[..]
    } else {
        made.push(all_samples(workspace));
        made.extend(workspace.groups.iter().cloned());
        &made[..]
    };
    let (mut made_new, read): (Vec<&Section>, Vec<&Section>) =
        workspace.sections.iter().partition(|s| s.span.is_empty());
    let mut order: Vec<&str> = read.iter().map(|s| s.name.as_str()).collect();
    let fresh = order.is_empty();
    if fresh {
        for node in default_head() {
            write::node(&mut text, LIST, &node);
        }
        order = vec!["Matrices", "Cytometers", "Groups", "SampleList"];
    }
    for required in ["Matrices", "Groups", "SampleList"] {
        if !order.contains(&required) {
            order.push(required);
        }
    }
    let editors_after = if order.contains(&"TableEditor") {
        "TableEditor"
    } else {
        "SampleList"
    };
    let mut written = HashSet::new();
    for (index, name) in order.iter().enumerate() {
        let kept = read.get(index).and_then(|s| s.node.as_ref());
        match *name {
            _ if kept.is_some_and(|node| node.local_name() == *name) => {
                if let Some(node) = kept {
                    write::node(&mut text, LIST, node);
                }
            }
            "Matrices" | "Groups" | "SampleList" if !written.insert(*name) => {}
            "Matrices" => {
                let listed: Vec<_> = workspace.matrices.iter().filter(|m| m.listed).collect();
                line(&mut text, LIST);
                write::tag::<&str, &str>(&mut text, "Matrices", &[], listed.is_empty());
                if !listed.is_empty() {
                    for matrix in listed {
                        write::matrix(&mut text, ITEM, &matrix.matrix);
                    }
                    line(&mut text, LIST);
                    write::end(&mut text, "Matrices");
                }
            }
            "Cytometers" => {
                if !workspace.cytometers.is_empty() {
                    line(&mut text, LIST);
                    text.push_str("<Cytometers>");
                    for cytometer in &workspace.cytometers {
                        write::node(&mut text, ITEM, &cytometer.node);
                    }
                    line(&mut text, LIST);
                    text.push_str("</Cytometers>");
                }
            }
            "Groups" => {
                line(&mut text, LIST);
                text.push_str("<Groups>");
                for group in groups {
                    let tree = Tree::new(&group.populations, &mut ids, |_| false);
                    write_group(&mut text, &tree, group);
                }
                line(&mut text, LIST);
                text.push_str("</Groups>");
            }
            "SampleList" => {
                line(&mut text, LIST);
                write::tag::<&str, &str>(&mut text, "SampleList", &[], workspace.samples.is_empty());
                if !workspace.samples.is_empty() {
                    for sample in &workspace.samples {
                        new_sample(&mut text, &mut ids, workspace, sample, keywords(sample));
                        out.write_all(text.as_bytes())?;
                        text.clear();
                    }
                    line(&mut text, LIST);
                    write::end(&mut text, "SampleList");
                }
            }
            _ => {}
        }
        if *name == editors_after {
            for node in made_new.drain(..).filter_map(|s| s.node.as_ref()) {
                write::node(&mut text, LIST, node);
            }
        }
    }
    if fresh {
        for name in ["Exports", "SOPS", "experiment", "weights"] {
            line(&mut text, LIST);
            write::tag::<&str, &str>(&mut text, name, &[], true);
        }
    }
    line(&mut text, 0);
    text.push_str("</Workspace>\n");
    out.write_all(text.as_bytes())?;
    Ok(())
}

/// An element FlowGo would not write the way the file has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    /// What kind of element: `gate`, `statistic`, `scale`, `population`,
    /// `sample`, `data set`, `group`, `group members`, `matrix`, `section`
    /// or `workspace`.
    pub what: &'static str,
    /// Where it is in the file.
    pub span: Span,
}

/// What [`audit`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Audit {
    /// How many elements were written and compared with the file.
    pub compared: usize,
    /// The ones that came out different.
    pub different: Vec<Difference>,
}

/// Writes every element of `workspace` that [`save`] can replace and
/// compares it with the bytes of the file it was read from.
///
/// An element that comes out identical is one FlowGo writes exactly as the
/// program that wrote the file did, so replacing it after an edit changes
/// nothing but the edit. A difference is not an error: it means the file
/// has something there the model does not hold or writes differently, such
/// as a comment inside a table. Sections kept whole are only written again
/// when their element is edited.
pub fn audit<R: Read + Seek>(source: &mut R, workspace: &Workspace) -> Result<Audit, WspError> {
    let mut audit = Audit::default();
    let mut ids = Ids::default();
    let mut bytes = Vec::new();
    let mut check = |what: &'static str, span: Span, fragment: String| -> Result<(), WspError> {
        bytes.clear();
        crate::rewrite::copy(source, span, &mut bytes)?;
        audit.compared += 1;
        if fragment.trim_start().as_bytes() != bytes.as_slice() {
            audit.different.push(Difference { what, span });
        }
        Ok(())
    };
    let render = |f: &dyn Fn(&mut String)| {
        let mut out = String::new();
        f(&mut out);
        out
    };
    let mut tree = |check: &mut dyn FnMut(&'static str, Span, String) -> Result<(), WspError>,
                    nodes: &[PopulationNode],
                    statistics: &[StatisticDef]|
     -> Result<(), WspError> {
        let tree = Tree::new(nodes, &mut ids, |_| true);
        for statistic in statistics.iter().chain(nodes.iter().flat_map(|n| &n.statistics)) {
            check(
                "statistic",
                statistic.span,
                render(&|out| write::statistic(out, 0, statistic)),
            )?;
        }
        for (index, node) in nodes.iter().enumerate() {
            let empty = node.spans.is_empty_tag();
            check(
                "population",
                node.spans.open,
                render(&|out| write::population_open(out, node, empty)),
            )?;
            if let Some(span) = node.spans.gate {
                // The depth of a gate: two below the sample or group node for
                // every level of the tree.
                let mut depth = 0;
                let mut at = node.parent.filter(|&p| p < index);
                while let Some(parent) = at {
                    depth += 2;
                    at = nodes[parent].parent.filter(|&p| p < parent);
                }
                let base =
                    if node.spans.open.start > workspace.samples_list.map_or(u64::MAX, |l| l.span.start) {
                        ITEM + 4
                    } else {
                        ITEM + 3
                    };
                check(
                    "gate",
                    span,
                    render(&|out| {
                        write::selector(out, base + depth, &tree, index);
                    }),
                )?;
            }
        }
        Ok(())
    };

    if !workspace.open_span.is_empty() {
        check(
            "workspace",
            workspace.open_span,
            render(&|out| write::tag(out, "Workspace", &workspace.attributes, false)),
        )?;
    }
    for section in &workspace.sections {
        if let Some(node) = &section.node {
            check(
                "section",
                section.span,
                render(&|out| write::node(out, LIST, node)),
            )?;
        }
    }
    for matrix in workspace.matrices.iter().filter(|m| !m.span.is_empty()) {
        check(
            "matrix",
            matrix.span,
            render(&|out| write::matrix(out, ITEM, &matrix.matrix)),
        )?;
    }
    for group in &workspace.groups {
        let empty = group.node.is_empty_tag();
        check(
            "group",
            group.node.open,
            render(&|out| write::group_open(out, group, empty)),
        )?;
        if let Some(span) = group.members_span {
            check(
                "group members",
                span,
                render(&|out| write::members(out, ITEM + 1, group)),
            )?;
        }
        tree(&mut check, &group.populations, &group.statistics)?;
    }
    for sample in &workspace.samples {
        if let Some(span) = sample.dataset_span {
            check("data set", span, render(&|out| write::data_set(out, 0, sample)))?;
        }
        for transform in &sample.transforms {
            check(
                "scale",
                transform.span,
                render(&|out| write::transform(out, ITEM + 2, transform)),
            )?;
        }
        if !sample.node.open.is_empty() {
            let empty = sample.node.is_empty_tag();
            check(
                "sample",
                sample.node.open,
                render(&|out| write::sample_open(out, sample, empty)),
            )?;
        }
        tree(&mut check, &sample.populations, &sample.statistics)?;
    }
    Ok(audit)
}
