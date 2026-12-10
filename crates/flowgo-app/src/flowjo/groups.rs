//! Sample groups between a FlowJo workspace and the open workspace.
//!
//! An import makes a FlowGo group of every group of the FlowJo workspace
//! but "All Samples", which FlowGo does not store: its settings, rules,
//! members and its own gates. Each leaves a [`GroupLink`] behind, which
//! holds the group as it was imported. A save compares each group with
//! its link and writes anew only what was changed in FlowGo, so a group
//! nobody touched goes back to FlowJo exactly as FlowJo wrote it. Groups
//! made in FlowGo are added, and groups removed in FlowGo are taken out.
//!
//! # Not verified against FlowJo
//!
//! Mase's workspaces hold one rule function, `Contains`. The names
//! written for FlowGo's other comparisons ([`function_of`]) follow
//! FlowJo's dialog wording and no file FlowJo wrote. A rule whose
//! function FlowGo does not know is not imported: the group then comes
//! in without rules, with FlowJo's members put in by hand, and its rules
//! stay in the FlowJo file unless the group's rules are edited.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use flowgo_analysis::TreeDef;
use flowgo_gate::PopulationId;
use flowgo_journal::{CommandError, Edit};
use flowgo_wsp::{Binder, Group, PopulationNode, Sample, Workspace};
use serde::{Deserialize, Serialize};

use super::export::nodes_of;
use super::import::{StoredDraft, bound, put_populations};
use crate::groups::{ALL_SAMPLES, Connector, Criterion, GROUP_KIND, GroupRecord, Test, tree_key};
use crate::sample::SampleRecord;

/// The journal kind that ties an imported group to its group in the
/// FlowJo workspace. The id is the group's id.
pub const GROUP_LINK_KIND: &str = "flowjo.group";

/// Which group of a FlowJo workspace a FlowGo group was imported from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupLink {
    /// The version of this record's layout. Currently 1.
    pub v: u32,
    /// The id of the [`OriginRecord`](super::OriginRecord).
    pub origin: u64,
    /// The group's name in the FlowJo workspace.
    pub name: String,
    /// The group as the import stored it.
    pub record: GroupRecord,
    /// Each imported gate of the group: its id in FlowGo, and its place
    /// in the group's populations as the reader lists them.
    #[serde(default)]
    pub populations: Vec<(u64, usize)>,
    /// The `sampleID` of the sample whose parameters the group's gates
    /// were read with.
    #[serde(default)]
    pub read_with: Option<String>,
}

/// One group of a FlowJo workspace, ready to import.
#[derive(Debug)]
pub(crate) struct ImportGroup {
    /// The record without its samples.
    record: GroupRecord,
    members: Vec<String>,
    included: Vec<String>,
    excluded: Vec<String>,
    populations: Vec<(usize, StoredDraft)>,
    read_with: Option<String>,
}

/// The comparison FlowJo names `function`, if FlowGo has it.
fn test_of(function: &str) -> Option<Test> {
    let plain: String = function
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    Some(match plain.as_str() {
        "contains" => Test::Contains,
        "doesnotcontain" | "doesntcontain" | "notcontains" => Test::DoesNotContain,
        "equals" | "is" | "isequalto" => Test::Equals,
        "doesnotequal" | "doesntequal" | "isnot" | "notequals" | "isnotequalto" => Test::DoesNotEqual,
        "startswith" | "beginswith" => Test::StartsWith,
        "endswith" => Test::EndsWith,
        _ => return None,
    })
}

/// The name written for a comparison. Only `Contains` was seen in a file
/// FlowJo wrote.
fn function_of(test: Test) -> &'static str {
    match test {
        Test::Contains => "Contains",
        Test::DoesNotContain => "Does Not Contain",
        Test::Equals => "Equals",
        Test::DoesNotEqual => "Does Not Equal",
        Test::StartsWith => "Starts With",
        Test::EndsWith => "Ends With",
    }
}

fn setting<'a>(group: &'a Group, key: &str) -> Option<&'a str> {
    group
        .settings
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn set(list: &mut Vec<(String, String)>, key: &str, value: &str) {
    match list.iter_mut().find(|(name, _)| name == key) {
        Some((_, old)) => value.clone_into(old),
        None => list.push((key.to_owned(), value.to_owned())),
    }
}

fn flag(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

/// `#rrggbb`, or nothing for anything else.
fn colour_of(text: &str) -> Option<String> {
    let digits = text.strip_prefix('#')?;
    (digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit())).then(|| text.to_lowercase())
}

/// The rules of a FlowJo group as FlowGo's, or nothing when one of them
/// uses a function FlowGo does not know.
fn criteria_of(group: &Group) -> Option<Vec<Criterion>> {
    group
        .criteria
        .iter()
        .map(|rule| {
            Some(Criterion {
                connector: if rule.connector.eq_ignore_ascii_case("or") {
                    Connector::Or
                } else {
                    Connector::And
                },
                keyword: rule.keyword.clone(),
                test: test_of(&rule.function)?,
                value: rule.value.clone(),
            })
        })
        .collect()
}

fn wsp_criteria(criteria: &[Criterion]) -> Vec<flowgo_wsp::Criterion> {
    criteria
        .iter()
        .map(|rule| flowgo_wsp::Criterion {
            connector: match rule.connector {
                Connector::And => "And",
                Connector::Or => "Or",
            }
            .to_owned(),
            keyword: rule.keyword.clone(),
            function: function_of(rule.test).to_owned(),
            value: rule.value.clone(),
        })
        .collect()
}

/// The sample of the workspace a group's gates are read with: one of
/// `usable` (by `sampleID`), a member of the group when there is one.
fn reader<'a>(workspace: &'a Workspace, group: &Group, usable: &HashSet<&str>) -> Option<&'a Sample> {
    let by_id = |id: &str| workspace.samples.iter().find(|sample| sample.id == id);
    group
        .sample_ids
        .iter()
        .filter(|id| usable.contains(id.as_str()))
        .find_map(|id| by_id(id))
        .or_else(|| workspace.samples.iter().find(|s| usable.contains(s.id.as_str())))
}

/// The gates of a group as the import stores them, read with a sample's
/// parameters and scales.
fn drafts(
    workspace: &Workspace,
    group: &Group,
    with: &Sample,
    binder: &mut Binder,
) -> (Vec<(usize, StoredDraft)>, Vec<String>) {
    let stand_in = Sample {
        populations: group.populations.clone(),
        ..with.clone()
    };
    let read = bound(workspace, &stand_in, binder);
    (read.populations, read.notes)
}

/// The groups of a FlowJo workspace, ready to import, and one line for
/// each thing that is left out. `usable` holds the `sampleID` of every
/// sample the import brings in.
pub(crate) fn import_groups(
    workspace: &Workspace,
    usable: &HashSet<&str>,
    binder: &mut Binder,
) -> (Vec<ImportGroup>, Vec<String>) {
    let mut groups = Vec::new();
    let mut notes = Vec::new();
    for group in &workspace.groups {
        let name = group.name.trim();
        if name.is_empty() || name.eq_ignore_ascii_case(ALL_SAMPLES) {
            continue;
        }
        let criteria = criteria_of(group).unwrap_or_else(|| {
            notes.push(format!(
                "group \"{name}\": its rules use a comparison FlowGo does not know, so its samples were \
                 put in by hand"
            ));
            Vec::new()
        });
        let (populations, read_with) = match reader(workspace, group, usable) {
            Some(with) if !group.populations.is_empty() => {
                let (populations, left_out) = drafts(workspace, group, with, binder);
                notes.extend(
                    left_out
                        .into_iter()
                        .map(|note| format!("group \"{name}\": {note}")),
                );
                (populations, Some(with.id.clone()))
            }
            _ => (Vec::new(), None),
        };
        groups.push(ImportGroup {
            record: GroupRecord {
                v: 1,
                name: name.to_owned(),
                live: setting(group, "live") != Some("0"),
                synchronized: setting(group, "synchronized") == Some("1"),
                colour: setting(group, "foreground").and_then(colour_of),
                criteria,
                included: BTreeSet::new(),
                excluded: BTreeSet::new(),
            },
            members: group.sample_ids.clone(),
            included: group.manually_included.clone(),
            excluded: group.excluded.clone(),
            populations,
            read_with,
        });
    }
    (groups, notes)
}

/// Stores the groups of an import. `sample_of` gives the new sample for a
/// FlowJo `sampleID`.
///
/// A group whose name the workspace already has is not made again: the
/// imported members join the group that is there.
pub(crate) fn put_groups(
    edit: &mut Edit<'_>,
    origin: u64,
    groups: &[ImportGroup],
    sample_of: &HashMap<&str, (u64, &SampleRecord)>,
) -> Result<(), CommandError> {
    let mut existing: HashMap<String, (String, GroupRecord)> = HashMap::new();
    for id in edit.ids(GROUP_KIND)? {
        if let Some(bytes) = edit.get(GROUP_KIND, &id)? {
            let record: GroupRecord = serde_json::from_slice(&bytes)?;
            existing.insert(record.name.to_lowercase(), (id, record));
        }
    }
    for group in groups {
        let mapped = |ids: &[String]| -> Vec<u64> {
            ids.iter()
                .filter_map(|id| sample_of.get(id.as_str()).map(|(sample, _)| *sample))
                .collect()
        };
        let members = mapped(&group.members);
        if let Some((id, record)) = existing.get_mut(&group.record.name.to_lowercase()) {
            let before = record.clone();
            for member in &members {
                record.excluded.remove(member);
                record.included.insert(*member);
            }
            if *record != before {
                edit.put(GROUP_KIND, id, &serde_json::to_vec(record)?)?;
            }
            continue;
        }
        let mut record = group.record.clone();
        record.included = mapped(&group.included).into_iter().collect();
        record.excluded = mapped(&group.excluded).into_iter().collect();
        // FlowJo's list of members is what counts: a member FlowGo's
        // reading of the rules would miss is put in by hand.
        for (member, sample) in group.members.iter().filter_map(|id| sample_of.get(id.as_str())) {
            if !record.holds(*member, sample) {
                record.excluded.remove(member);
                record.included.insert(*member);
            }
        }
        let id = edit.new_id();
        edit.put(GROUP_KIND, &id.to_string(), &serde_json::to_vec(&record)?)?;
        let ids = put_populations(edit, &tree_key(id), &group.populations)?;
        let link = GroupLink {
            v: 1,
            origin,
            name: record.name.clone(),
            record,
            populations: ids.iter().map(|(index, id)| (id.0, *index)).collect(),
            read_with: group.read_with.clone(),
        };
        edit.put(GROUP_LINK_KIND, &id.to_string(), &serde_json::to_vec(&link)?)?;
        // Kept so that a later group of the same name joins this one.
        existing.insert(link.name.to_lowercase(), (id.to_string(), link.record));
    }
    Ok(())
}

/// What a save needs to know of the open workspace's groups.
pub(crate) struct GroupsNow<'a> {
    /// Every group by id.
    pub(crate) groups: &'a BTreeMap<u64, GroupRecord>,
    /// The links of imported groups by group id.
    pub(crate) links: &'a BTreeMap<u64, GroupLink>,
    /// The groups' own gates by group id.
    pub(crate) trees: &'a BTreeMap<u64, TreeDef>,
    /// The samples by id.
    pub(crate) samples: &'a BTreeMap<u64, SampleRecord>,
    /// The `sampleID` each sample is written under.
    pub(crate) wsp_of: &'a BTreeMap<u64, String>,
}

impl GroupsNow<'_> {
    fn members(&self, record: &GroupRecord) -> Vec<String> {
        self.samples
            .iter()
            .filter(|(id, sample)| record.holds(**id, sample))
            .filter_map(|(id, _)| self.wsp_of.get(id).cloned())
            .collect()
    }

    fn mapped(&self, ids: &BTreeSet<u64>) -> Vec<String> {
        ids.iter().filter_map(|id| self.wsp_of.get(id).cloned()).collect()
    }

    /// The gates of a group as FlowJo's populations.
    fn nodes(&self, id: u64, name: &str, notes: &mut Vec<String>) -> Vec<PopulationNode> {
        let Some(tree) = self.trees.get(&id) else {
            return Vec::new();
        };
        let (mut nodes, unwritten) = nodes_of(tree, &HashMap::new());
        for (population, why) in unwritten {
            notes.push(format!(
                "Group {name}: the population {population} is not written. {why}"
            ));
        }
        for node in &mut nodes {
            set(&mut node.attributes, "owningGroup", name);
        }
        nodes
    }

    /// A group made in FlowGo as FlowJo's.
    fn fresh(&self, id: u64, record: &GroupRecord, notes: &mut Vec<String>) -> Group {
        let mut settings = Vec::new();
        for (key, value) in [
            ("name", record.name.as_str()),
            ("live", flag(record.live)),
            ("role", "ws.group.dlog.undefined"),
            ("key", ""),
            ("synchronized", flag(record.synchronized)),
            ("foreground", record.colour.as_deref().unwrap_or("#000000")),
            ("fontStyle", "plain"),
        ] {
            settings.push((key.to_owned(), value.to_owned()));
        }
        Group {
            name: record.name.clone(),
            settings,
            criteria: wsp_criteria(&record.criteria),
            sample_ids: self.members(record),
            manually_included: self.mapped(&record.included),
            excluded: self.mapped(&record.excluded),
            populations: self.nodes(id, &record.name, notes),
            ..Group::default()
        }
    }

    /// Whether a group's gates are the ones the import stored.
    fn same_gates(
        &self,
        original: &Workspace,
        before: &Group,
        id: u64,
        link: &GroupLink,
        binder: &mut Binder,
    ) -> bool {
        let tree = self.trees.get(&id);
        let id_of: BTreeMap<usize, PopulationId> = link
            .populations
            .iter()
            .map(|(population, at)| (*at, PopulationId(*population)))
            .collect();
        let made = tree.map_or(0, |tree| tree.populations().count());
        if made != id_of.len() {
            return false;
        }
        if id_of.is_empty() {
            return true;
        }
        let Some(with) = link
            .read_with
            .as_ref()
            .and_then(|id| original.samples.iter().find(|sample| sample.id == *id))
        else {
            return false;
        };
        let known = |at: usize| id_of.get(&at).copied();
        let (then, _) = drafts(original, before, with, binder);
        let then: BTreeMap<usize, StoredDraft> = then.into_iter().collect();
        id_of.iter().all(|(at, population)| {
            let now = tree.and_then(|tree| tree.population(*population));
            let then = then.get(at).and_then(|draft| draft.stored(known));
            now.is_some() && now == then.as_ref()
        })
    }

    /// Brings one group of the FlowJo file up to date. `ours` holds the
    /// `sampleID` of every sample FlowGo has; the other samples of the
    /// file stay in the group as FlowJo listed them.
    fn update(
        &self,
        group: &mut Group,
        record: &GroupRecord,
        link: &GroupLink,
        ours: &HashSet<&str>,
    ) -> Option<(String, String)> {
        let now = self.members(record);
        let is_member: HashSet<&str> = now.iter().map(String::as_str).collect();
        let mut listed: Vec<String> = group
            .sample_ids
            .iter()
            .filter(|id| !ours.contains(id.as_str()) || is_member.contains(id.as_str()))
            .cloned()
            .collect();
        for member in &now {
            if !listed.contains(member) {
                listed.push(member.clone());
            }
        }
        if listed != group.sample_ids {
            group.sample_ids = listed;
        }
        let was = &link.record;
        let by_hand = |old: &[String], ids: &BTreeSet<u64>| -> Vec<String> {
            let mut list: Vec<String> = old
                .iter()
                .filter(|id| !ours.contains(id.as_str()))
                .cloned()
                .collect();
            list.extend(self.mapped(ids));
            list
        };
        if record.included != was.included {
            group.manually_included = by_hand(&group.manually_included, &record.included);
        }
        if record.excluded != was.excluded {
            group.excluded = by_hand(&group.excluded, &record.excluded);
        }
        if record.criteria != was.criteria {
            group.criteria = wsp_criteria(&record.criteria);
        }
        if record.live != was.live {
            set(&mut group.settings, "live", flag(record.live));
        }
        if record.synchronized != was.synchronized {
            set(&mut group.settings, "synchronized", flag(record.synchronized));
        }
        if record.colour != was.colour {
            set(
                &mut group.settings,
                "foreground",
                record.colour.as_deref().unwrap_or("#000000"),
            );
        }
        if record.name == group.name {
            return None;
        }
        let renamed = (group.name.clone(), record.name.clone());
        group.name.clone_from(&record.name);
        set(&mut group.settings, "name", &record.name);
        if group.attributes.iter().any(|(key, _)| key == "owningGroup") {
            set(&mut group.attributes, "owningGroup", &record.name);
        }
        for node in &mut group.populations {
            rename_owner(&mut node.attributes, &renamed.0, &renamed.1);
        }
        Some(renamed)
    }

    /// Carries the groups of the open workspace into a FlowJo workspace
    /// that is being saved from `original`: `edited` is changed, and one
    /// line is added to `notes` for each thing that cannot be written.
    pub(crate) fn carry(
        &self,
        origin: u64,
        original: &Workspace,
        edited: &mut Workspace,
        binder: &mut Binder,
        notes: &mut Vec<String>,
    ) {
        let ours: HashSet<&str> = self.wsp_of.values().map(String::as_str).collect();
        let linked: HashMap<&str, (u64, &GroupLink)> = self
            .links
            .iter()
            .filter(|(_, link)| link.origin == origin)
            .map(|(id, link)| (link.name.as_str(), (*id, link)))
            .collect();
        let mut written: HashSet<u64> = HashSet::new();
        let mut removed: Vec<String> = Vec::new();
        let mut renamed: Vec<(String, String)> = Vec::new();
        for group in &mut edited.groups {
            let Some((id, link)) = linked.get(group.name.as_str()) else {
                continue;
            };
            let Some(record) = self.groups.get(id) else {
                removed.push(group.name.clone());
                continue;
            };
            written.insert(*id);
            let before = original.groups.iter().find(|before| before.name == group.name);
            if !before.is_some_and(|before| self.same_gates(original, before, *id, link, binder)) {
                group.populations = self.nodes(*id, &record.name, notes);
            }
            renamed.extend(self.update(group, record, link, &ours));
        }
        if !removed.is_empty() {
            edited.groups.retain(|group| !removed.contains(&group.name));
        }
        for (id, record) in self.groups {
            if written.contains(id) {
                continue;
            }
            let same_name = edited
                .groups
                .iter_mut()
                .find(|group| group.name.eq_ignore_ascii_case(&record.name));
            match same_name {
                // FlowJo's group of that name takes the members.
                Some(group) => {
                    for member in self.members(record) {
                        if !group.sample_ids.contains(&member) {
                            group.sample_ids.push(member.clone());
                            group.manually_included.push(member);
                        }
                    }
                }
                None => edited.groups.push(self.fresh(*id, record, notes)),
            }
        }
        // FlowJo marks each gate with the group it came from, by name.
        for (old, new) in &renamed {
            for sample in &mut edited.samples {
                for node in &mut sample.populations {
                    rename_owner(&mut node.attributes, old, new);
                    for statistic in &mut node.statistics {
                        rename_owner(&mut statistic.attributes, old, new);
                    }
                }
            }
        }
        for name in &removed {
            for sample in &mut edited.samples {
                for node in &mut sample.populations {
                    rename_owner(&mut node.attributes, name, "");
                    for statistic in &mut node.statistics {
                        rename_owner(&mut statistic.attributes, name, "");
                    }
                }
            }
        }
    }

    /// The groups of a workspace that is written whole.
    pub(crate) fn all(&self, notes: &mut Vec<String>) -> Vec<Group> {
        self.groups
            .iter()
            .map(|(id, record)| self.fresh(*id, record, notes))
            .collect()
    }
}

fn rename_owner(attributes: &mut [(String, String)], old: &str, new: &str) {
    for (key, value) in attributes {
        if key == "owningGroup" && value == old {
            new.clone_into(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flowjo_rule_functions_are_read_and_written() {
        for test in [
            Test::Contains,
            Test::DoesNotContain,
            Test::Equals,
            Test::DoesNotEqual,
            Test::StartsWith,
            Test::EndsWith,
        ] {
            assert_eq!(test_of(function_of(test)), Some(test));
        }
        assert_eq!(test_of("contains"), Some(Test::Contains));
        assert_eq!(test_of("Sounds Like"), None);
    }

    #[test]
    fn only_six_digit_colours_are_taken() {
        assert_eq!(colour_of("#0000D0").as_deref(), Some("#0000d0"));
        assert_eq!(colour_of("blue"), None);
        assert_eq!(colour_of("#00d"), None);
    }
}
