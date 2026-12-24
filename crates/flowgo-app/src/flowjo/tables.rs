//! The tables of the open workspace in a FlowJo workspace being saved.
//!
//! An imported table keeps a [`TableLink`]: which table of the FlowJo file
//! it is, the table as it was imported, and which of FlowJo's columns each
//! of its columns is. A save that starts from that file leaves an
//! untouched table as FlowJo wrote it. A changed one keeps FlowJo's
//! element and replaces only what changed: its name, and its columns,
//! where a column that is still there keeps FlowJo's own element (its
//! header and hidden state updated) and a column FlowGo could not import
//! stays where it was. A table removed in FlowGo is removed, and a
//! table made in FlowGo is added at the end, over FlowJo's "All Samples"
//! group, since a FlowGo table chooses its rows when it is run.

use std::collections::{BTreeMap, HashSet};

use flowgo_table::{ColumnDefinition, ColumnValue};
use flowgo_wsp::{Section, Span, Workspace, XmlNode, new_column, new_table, new_table_editor};
use serde::{Deserialize, Serialize};

use crate::tables::{ColumnRecord, TableRecord};

/// The journal kind that ties an imported table to its table in the
/// FlowJo workspace. The id is the table's id.
pub const TABLE_LINK_KIND: &str = "flowjo.table";

/// Which table of a FlowJo workspace a FlowGo table was imported from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableLink {
    /// The version of this record's layout. Currently 1.
    pub v: u32,
    /// The id of the [`OriginRecord`](super::OriginRecord).
    pub origin: u64,
    /// The table's name in the FlowJo workspace, as written there.
    pub name: String,
    /// Its place among the tables of the FlowJo workspace.
    pub place: usize,
    /// The table as the import stored it.
    pub record: TableRecord,
    /// For each column of [`record`](Self::record), its place among the
    /// `TColumn` elements of FlowJo's table.
    pub columns: Vec<usize>,
}

impl TableLink {
    /// The link of a FlowJo table, for a table imported from it now or
    /// before links were kept.
    fn of(origin: u64, place: usize, table: &XmlNode) -> TableLink {
        let table = flowgo_wsp::Table::from_node(table);
        let import = table.definition();
        let left: HashSet<usize> = import.left_out.iter().map(|column| column.index).collect();
        TableLink {
            v: 1,
            origin,
            name: table.name().to_owned(),
            place,
            record: TableRecord::from_definition(&import.definition),
            columns: (0..table.columns().len())
                .filter(|at| !left.contains(at))
                .collect(),
        }
    }
}

/// The links of the tables of a FlowJo workspace being imported, in the
/// order of [`Workspace::tables`].
pub(crate) fn links_of(origin: u64, workspace: &Workspace) -> Vec<TableLink> {
    workspace
        .tables()
        .iter()
        .enumerate()
        .map(|(place, table)| TableLink::of(origin, place, table.node()))
        .collect()
}

/// What a save needs to know of the open workspace's tables.
pub(crate) struct TablesNow<'a> {
    /// Every table by id.
    pub(crate) tables: &'a BTreeMap<u64, TableRecord>,
    /// The links of imported tables by table id.
    pub(crate) links: &'a BTreeMap<u64, TableLink>,
}

/// The places of the `Table` children of a `TableEditor`.
fn table_places(editor: &XmlNode) -> Vec<usize> {
    editor
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| child.local_name() == "Table")
        .map(|(at, _)| at)
        .collect()
}

/// The places of the `TColumn` children of a `Table`.
fn column_places(table: &XmlNode) -> Vec<usize> {
    table
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| child.local_name() == "TColumn")
        .map(|(at, _)| at)
        .collect()
}

/// FlowJo's table of this name that no other table claimed, at `place`
/// among the tables when it is there, else the first.
fn find(
    editor: &XmlNode,
    places: &[usize],
    name: &str,
    place: Option<usize>,
    claimed: &HashSet<usize>,
) -> Option<usize> {
    let named = |at: &usize| editor.children[*at].attr("name") == Some(name) && !claimed.contains(at);
    place
        .and_then(|place| places.get(place).copied())
        .filter(named)
        .or_else(|| places.iter().copied().find(named))
}

/// What a column shows, without its header and hidden state.
fn same_value(a: &ColumnRecord, b: &ColumnRecord) -> bool {
    a.value == b.value
}

/// The stain label of a parameter, from a matrix it is a labelled result
/// of, or else from the first sample that has it.
fn label_of(workspace: &Workspace, parameter: &str) -> Option<String> {
    let measured = workspace.matrices.iter().find_map(|matrix| {
        let at = matrix
            .matrix
            .output_names()
            .iter()
            .position(|name| name == parameter)?;
        matrix.matrix.outputs().get(at)?.label.clone()
    });
    measured.or_else(|| {
        workspace.samples.iter().find_map(|sample| {
            sample
                .parameters
                .iter()
                .find(|name| &*name.name == parameter)
                .map(|name| name.label.to_string())
        })
    })
}

/// FlowJo's element for a column made or changed in FlowGo.
fn column_node(workspace: &Workspace, column: &ColumnRecord, first: &str) -> XmlNode {
    let definition: ColumnDefinition = column.definition();
    let label = match &definition.value {
        ColumnValue::Statistic {
            parameter: Some(parameter),
            ..
        } => label_of(workspace, parameter),
        _ => None,
    };
    new_column(&definition, label.as_deref(), first)
}

/// The `sampleID` of the first sample of a group, or empty.
fn first_of(workspace: &Workspace, group: &str) -> String {
    workspace
        .group(group)
        .and_then(|group| group.sample_ids.first().cloned())
        .or_else(|| workspace.samples.first().map(|sample| sample.id.clone()))
        .unwrap_or_default()
}

impl TablesNow<'_> {
    /// A table made in FlowGo, as FlowJo's element.
    fn fresh(workspace: &Workspace, record: &TableRecord) -> XmlNode {
        let first = first_of(workspace, "All Samples");
        let columns = record
            .columns
            .iter()
            .map(|column| column_node(workspace, column, &first))
            .collect();
        new_table(&record.name, "All Samples", &first, columns)
    }

    /// Writes the changes of `record` into FlowJo's element of the table it
    /// was imported as.
    fn update(workspace: &Workspace, table: &mut XmlNode, record: &TableRecord, link: &TableLink) {
        if record.name != link.record.name {
            table.set("name", &record.name);
        }
        let group = table
            .child("Iteration")
            .and_then(|iteration| iteration.attr("groupName"))
            .unwrap_or_default()
            .to_owned();
        let first = first_of(workspace, &group);
        let places = column_places(table);
        let old: Vec<XmlNode> = places.iter().map(|at| table.children[*at].clone()).collect();

        // Each column now: FlowJo's element of the imported column it still
        // is, or a new one. `from` is its place among FlowJo's columns.
        let mut claimed: HashSet<usize> = HashSet::new();
        let mut now: Vec<(Option<usize>, XmlNode)> = Vec::new();
        for column in &record.columns {
            let kept = link
                .record
                .columns
                .iter()
                .zip(&link.columns)
                .find(|(was, at)| same_value(was, column) && !claimed.contains(*at) && **at < old.len())
                .map(|(was, at)| (was, *at));
            match kept {
                Some((was, at)) => {
                    claimed.insert(at);
                    let mut node = old[at].clone();
                    if was.rename != column.rename {
                        node.set("rename", column.rename.as_deref().unwrap_or_default());
                    }
                    if was.hidden != column.hidden {
                        node.set("ishiddencolumn", if column.hidden { "1" } else { "0" });
                    }
                    now.push((Some(at), node));
                }
                None => now.push((None, column_node(workspace, column, &first))),
            }
        }
        // FlowJo's columns that FlowGo did not import stay, each after the
        // column that came before it in FlowJo's table.
        let imported: HashSet<usize> = link.columns.iter().copied().collect();
        for (at, node) in old.iter().enumerate().filter(|(at, _)| !imported.contains(at)) {
            let after = now
                .iter()
                .rposition(|(from, _)| from.is_some_and(|from| from < at))
                .map_or(0, |place| place + 1);
            now.insert(after, (Some(at), node.clone()));
        }

        let start = places.first().copied().unwrap_or(table.children.len());
        for at in places.into_iter().rev() {
            table.children.remove(at);
        }
        table
            .children
            .splice(start..start, now.into_iter().map(|(_, node)| node));
    }

    /// Carries the tables of the open workspace into a FlowJo workspace
    /// that is being saved from the file of `origin`. `file` is the name of
    /// the file being written.
    pub(crate) fn carry(&self, origin: u64, file: &str, edited: &mut Workspace) {
        let section = edited
            .sections
            .iter()
            .position(|section| section.name == "TableEditor" && section.node.is_some());
        if section.is_none() && self.tables.is_empty() {
            return;
        }
        let mut editor = match section {
            Some(at) => edited.sections[at].node.take().unwrap_or_default(),
            None => new_table_editor(file),
        };
        let places = table_places(&editor);
        let mut claimed: HashSet<usize> = HashSet::new();
        let mut removed: Vec<usize> = Vec::new();
        let mut renamed: Vec<(String, String)> = Vec::new();
        let mut fresh: Vec<&TableRecord> = Vec::new();

        // Imported tables first, then the rest: a table imported before
        // links were kept is matched to FlowJo's table of its name.
        let linked = self
            .links
            .iter()
            .filter(|(_, link)| link.origin == origin)
            .map(|(id, link)| (*id, Some(link)));
        let unlinked = self
            .tables
            .keys()
            .filter(|id| self.links.get(id).is_none_or(|link| link.origin != origin))
            .map(|id| (*id, None));
        let mut work: Vec<(u64, Option<TableLink>)> = linked.map(|(id, link)| (id, link.cloned())).collect();
        work.extend(unlinked);
        for (id, link) in work {
            let record = self.tables.get(&id);
            let (at, link) = match link {
                Some(link) => (
                    find(&editor, &places, &link.name, Some(link.place), &claimed),
                    Some(link),
                ),
                None => {
                    match record.and_then(|record| find(&editor, &places, &record.name, None, &claimed)) {
                        Some(at) => {
                            let place = places.iter().position(|place| *place == at).unwrap_or(0);
                            (Some(at), Some(TableLink::of(origin, place, &editor.children[at])))
                        }
                        None => (None, None),
                    }
                }
            };
            let (Some(at), Some(link)) = (at, link) else {
                // The file does not have the table: what FlowGo holds of
                // it is written as a new one.
                fresh.extend(record);
                continue;
            };
            claimed.insert(at);
            match record {
                None => removed.push(at),
                // How FlowGo puts the samples together is not in the file.
                Some(record) if record.name == link.record.name && record.columns == link.record.columns => {}
                Some(record) => {
                    if record.name != link.name {
                        renamed.push((link.name.clone(), record.name.clone()));
                    }
                    Self::update(edited, &mut editor.children[at], record, &link);
                }
            }
        }
        removed.sort_unstable();
        for at in removed.into_iter().rev() {
            editor.children.remove(at);
        }
        let new: Vec<XmlNode> = fresh.iter().map(|record| Self::fresh(edited, record)).collect();
        let after = table_places(&editor).last().map_or(0, |at| at + 1);
        editor.children.splice(after..after, new);

        // FlowJo opens the editor on the table it names.
        let current = editor.attr("current").unwrap_or_default().to_owned();
        if let Some((_, new)) = renamed.iter().find(|(old, _)| *old == current) {
            editor.set("current", new);
        }
        let names: Vec<String> = table_places(&editor)
            .into_iter()
            .filter_map(|at| editor.children[at].attr("name").map(str::to_owned))
            .collect();
        if !names
            .iter()
            .any(|name| Some(name.as_str()) == editor.attr("current"))
        {
            editor.set("current", names.first().map_or("", String::as_str));
        }

        match section {
            Some(at) => edited.sections[at].node = Some(editor),
            None => {
                let after = edited
                    .sections
                    .iter()
                    .position(|section| section.name == "SampleList")
                    .map_or(edited.sections.len(), |at| at + 1);
                edited.sections.insert(
                    after,
                    Section {
                        name: "TableEditor".to_owned(),
                        span: Span::default(),
                        node: Some(editor),
                    },
                );
            }
        }
    }

    /// Adds the tables to a workspace that is written whole, before its
    /// layouts. `file` is the name of the file being written.
    pub(crate) fn all(&self, file: &str, workspace: &mut Workspace) {
        if self.tables.is_empty() {
            return;
        }
        let tables: Vec<XmlNode> = self
            .tables
            .values()
            .map(|record| Self::fresh(workspace, record))
            .collect();
        let mut editor = new_table_editor(file);
        if let Some(first) = tables.first().and_then(|table| table.attr("name")) {
            let first = first.to_owned();
            editor.set("current", &first);
        }
        editor.children = tables;
        let at = workspace
            .sections
            .iter()
            .position(|section| section.name == "LayoutEditor")
            .unwrap_or(workspace.sections.len());
        workspace.sections.insert(
            at,
            Section {
                name: "TableEditor".to_owned(),
                span: Span::default(),
                node: Some(editor),
            },
        );
    }
}
