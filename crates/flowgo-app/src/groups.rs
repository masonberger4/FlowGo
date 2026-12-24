//! Named sample groups, like the groups of a FlowJo workspace.
//!
//! A group is a name, a list of samples and, optionally, rules on keyword
//! values. A *live* group takes every sample that fits its rules, also the
//! ones added later. A group can hold gates of its own: "apply to group"
//! copies a sample's gates to the group and to each of its members, and a
//! sample that joins a live group later gets the group's gates.
//!
//! A group is stored in the journal under [`GROUP_KIND`], so creating,
//! changing and removing one are steps of undo. Its gates are a gating tree
//! with the key `group:<id>`.
//!
//! "All Samples" is not stored: every sample is in it, and the interface
//! shows it itself.
//!
//! Reading and writing groups in FlowJo workspaces is in `flowjo/groups.rs`.
//! Not here yet: a rule can only name a keyword that the sample list keeps
//! (see [`Session::group_keywords`]).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use flowgo_analysis::{Batch, CopyTree, RemoveTree, SyncTree, own_populations};
use flowgo_journal::{Command, CommandError, Edit, Effect, Step};
use serde::{Deserialize, Serialize};

use crate::analysis::gate_report;
use crate::error::AppError;
use crate::gate_copies::{CopyGatesTo, SyncGates, Via};
use crate::gating::GateReport;
use crate::sample::{SAMPLE_KIND, SampleRecord};
use crate::session::{Open, Session, WorkspaceState, run};

/// The journal kind of a group object.
pub const GROUP_KIND: &str = "group";

/// The name of the group every sample is in. No stored group may have it.
pub const ALL_SAMPLES: &str = "All Samples";

/// The rule name that stands for the sample's file name.
pub const NAME_KEYWORD: &str = "NAME";

/// The most groups one "create groups from keyword" may make.
const MAX_GROUPS_PER_KEYWORD: usize = 200;

/// The longest group name, in characters.
const MAX_NAME_CHARS: usize = 200;

/// The key of the gating tree that holds a group's own gates.
pub fn tree_key(group: u64) -> String {
    format!("group:{group}")
}

/// How a rule joins the rules before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connector {
    /// The rules before it and this one must both hold.
    #[default]
    And,
    /// The rules before it or this one must hold.
    Or,
}

/// How a rule compares a keyword's value. Letter case is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Test {
    /// The value holds the text somewhere.
    #[default]
    Contains,
    /// The value does not hold the text.
    DoesNotContain,
    /// The value is the text.
    Equals,
    /// The value is not the text.
    DoesNotEqual,
    /// The value begins with the text.
    StartsWith,
    /// The value ends with the text.
    EndsWith,
}

/// One rule of a group: a keyword, a comparison and a text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Criterion {
    /// How this rule joins the ones before it. Ignored on the first rule.
    #[serde(default)]
    pub connector: Connector,
    /// The keyword, such as `$FIL`, or `NAME` for the file's name.
    pub keyword: String,
    /// The comparison.
    #[serde(default)]
    pub test: Test,
    /// The text to compare the keyword's value with.
    pub value: String,
}

impl Criterion {
    fn holds(&self, sample: &SampleRecord) -> bool {
        let keyword = self.keyword.trim().to_uppercase();
        let found = if keyword == NAME_KEYWORD {
            Some(sample.name.as_str())
        } else {
            sample.value(&keyword)
        };
        // A sample without the keyword fits no rule, not even a negative
        // one: it says nothing about that keyword.
        let Some(found) = found else {
            return false;
        };
        let found = found.to_lowercase();
        let wanted = self.value.to_lowercase();
        match self.test {
            Test::Contains => found.contains(&wanted),
            Test::DoesNotContain => !found.contains(&wanted),
            Test::Equals => found == wanted,
            Test::DoesNotEqual => found != wanted,
            Test::StartsWith => found.starts_with(&wanted),
            Test::EndsWith => found.ends_with(&wanted),
        }
    }
}

/// What a workspace stores for one group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRecord {
    /// The version of this record's layout. Currently 1.
    pub v: u32,
    /// The group's name. No two groups share one.
    pub name: String,
    /// Whether the group takes every sample that fits its rules, also
    /// samples added later.
    #[serde(default)]
    pub live: bool,
    /// FlowJo's "Synchronize Gates". Stored, not acted on yet.
    #[serde(default)]
    pub synchronized: bool,
    /// The colour the group's rows are shown in, as `#rrggbb`.
    #[serde(default)]
    pub colour: Option<String>,
    /// The rules, joined from left to right.
    #[serde(default)]
    pub criteria: Vec<Criterion>,
    /// Samples put into the group by hand, whatever the rules say.
    #[serde(default)]
    pub included: BTreeSet<u64>,
    /// Samples taken out of the group by hand, whatever the rules say.
    #[serde(default)]
    pub excluded: BTreeSet<u64>,
}

impl GroupRecord {
    /// Whether the rules hold for a sample. A group without rules fits none.
    pub fn fits(&self, sample: &SampleRecord) -> bool {
        let mut rules = self.criteria.iter();
        let Some(first) = rules.next() else {
            return false;
        };
        rules.fold(first.holds(sample), |so_far, rule| match rule.connector {
            Connector::And => so_far && rule.holds(sample),
            Connector::Or => so_far || rule.holds(sample),
        })
    }

    /// Whether a sample is in the group.
    pub fn holds(&self, id: u64, sample: &SampleRecord) -> bool {
        !self.excluded.contains(&id) && (self.included.contains(&id) || (self.live && self.fits(sample)))
    }

    pub(crate) fn members(&self, samples: &BTreeMap<u64, SampleRecord>) -> Vec<u64> {
        samples
            .iter()
            .filter(|(id, sample)| self.holds(**id, sample))
            .map(|(id, _)| *id)
            .collect()
    }
}

/// Synchronize Gates: for every synchronized group that holds `sample`,
/// a command that makes the group's own tree and its other members match
/// the sample's tree. It goes after the commands that change the sample,
/// in the same step, so that one undo takes back the change everywhere.
pub(crate) fn sync_commands(open: &Open, sample: u64) -> Result<Vec<Box<dyn Command + Send>>, AppError> {
    let Some(record) = open.samples.get(&sample) else {
        return Ok(Vec::new());
    };
    let mut commands: Vec<Box<dyn Command + Send>> = Vec::new();
    for (id, group) in stored(open)? {
        if !group.synchronized || !group.holds(sample, record) {
            continue;
        }
        let from = sample.to_string();
        let own = own_populations(open.model.tree(&from), open.model.tree(&tree_key(id)));
        commands.push(Box::new(SyncGates {
            sync: SyncTree {
                from,
                own,
                group: tree_key(id),
                to: group
                    .members(&open.samples)
                    .into_iter()
                    .filter(|member| *member != sample)
                    .map(|member| member.to_string())
                    .collect(),
            },
            name: group.name,
        }));
    }
    Ok(commands)
}

/// One group as `groups.list` gives it.
#[derive(Debug, Clone, Serialize)]
pub struct GroupRow {
    /// The group's id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// Whether it takes fitting samples by itself.
    pub live: bool,
    /// FlowJo's "Synchronize Gates" flag.
    pub synchronized: bool,
    /// Its colour, as `#rrggbb`.
    pub colour: Option<String>,
    /// Its rules.
    pub criteria: Vec<Criterion>,
    /// The samples in it, in the order of the sample list.
    pub members: Vec<u64>,
    /// How many gates the group itself holds.
    pub gates: usize,
}

/// One keyword a rule can name, as `groups.keywords` gives it.
#[derive(Debug, Clone, Serialize)]
pub struct KeywordRow {
    /// The keyword.
    pub keyword: String,
    /// How many different values the samples have for it.
    pub values: usize,
}

/// What a command that changes groups reports.
#[derive(Debug, Clone, Serialize)]
pub struct GroupReport {
    /// False when there was nothing to do.
    pub done: bool,
    /// The step's label, as the Edit menu shows it.
    pub label: Option<String>,
    /// The ids of the groups the step created.
    pub ids: Vec<u64>,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// The arguments of `groups.create`.
#[derive(Debug, Deserialize)]
pub struct CreateGroup {
    /// The group's name.
    pub name: String,
    /// Whether it is a live group. By default it is.
    #[serde(default = "yes")]
    pub live: bool,
    /// Its rules.
    #[serde(default)]
    pub criteria: Vec<Criterion>,
    /// Samples to put into it by hand.
    #[serde(default)]
    pub samples: Vec<u64>,
    /// Its colour, as `#rrggbb`.
    #[serde(default)]
    pub colour: Option<String>,
}

fn yes() -> bool {
    true
}

/// The arguments of `groups.update`. What is left out stays as it is.
#[derive(Debug, Deserialize)]
pub struct UpdateGroup {
    /// The group.
    pub group: u64,
    /// A new name.
    #[serde(default)]
    pub name: Option<String>,
    /// Whether it is a live group.
    #[serde(default)]
    pub live: Option<bool>,
    /// FlowJo's "Synchronize Gates" flag.
    #[serde(default)]
    pub synchronized: Option<bool>,
    /// New rules, replacing the old ones.
    #[serde(default)]
    pub criteria: Option<Vec<Criterion>>,
    /// A new colour as `#rrggbb`, or an empty text for none.
    #[serde(default)]
    pub colour: Option<String>,
}

/// The arguments of `groups.remove`.
#[derive(Debug, Deserialize)]
pub struct GroupArgs {
    /// The group.
    pub group: u64,
}

/// The arguments of `groups.add_samples` and `groups.remove_samples`.
#[derive(Debug, Deserialize)]
pub struct GroupSamples {
    /// The group.
    pub group: u64,
    /// The samples to put in or take out.
    pub samples: Vec<u64>,
}

/// The arguments of `groups.by_keyword`.
#[derive(Debug, Deserialize)]
pub struct ByKeyword {
    /// The keyword to make one group per value of.
    pub keyword: String,
}

/// The arguments of `groups.apply`.
#[derive(Debug, Deserialize)]
pub struct ApplyGroup {
    /// The group.
    pub group: u64,
    /// The sample whose gates become the group's. Left out, the gates the
    /// group already holds are applied to its members again.
    #[serde(default)]
    pub from: Option<u64>,
}

/// Every group of the workspace by id.
pub(crate) fn stored(open: &Open) -> Result<BTreeMap<u64, GroupRecord>, AppError> {
    let mut groups = BTreeMap::new();
    let mut bad = None;
    open.file.for_each(GROUP_KIND, |id, bytes| {
        match (id.parse::<u64>(), serde_json::from_slice::<GroupRecord>(bytes)) {
            (Ok(id), Ok(record)) => {
                groups.insert(id, record);
            }
            _ => bad = Some(id.to_owned()),
        }
    })?;
    match bad {
        Some(id) => Err(AppError::new(
            "damaged",
            format!("The workspace holds a group {id} that this FlowGo cannot read."),
        )),
        None => Ok(groups),
    }
}

fn put(edit: &mut Edit<'_>, id: u64, record: &GroupRecord) -> Result<(), CommandError> {
    edit.put(GROUP_KIND, &id.to_string(), &serde_json::to_vec(record)?)?;
    Ok(())
}

fn no_group(id: u64) -> AppError {
    AppError::not_found(format!("The workspace has no group {id}."))
}

/// A name ready to store, or why it cannot be one.
fn checked_name(
    name: &str,
    groups: &BTreeMap<u64, GroupRecord>,
    except: Option<u64>,
) -> Result<String, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::invalid("A group needs a name."));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(AppError::invalid(format!(
            "A group's name can have at most {MAX_NAME_CHARS} characters."
        )));
    }
    let lower = name.to_lowercase();
    let taken = lower == ALL_SAMPLES.to_lowercase()
        || groups
            .iter()
            .any(|(id, group)| Some(*id) != except && group.name.to_lowercase() == lower);
    if taken {
        return Err(AppError::invalid(format!(
            "There is already a group named {name}."
        )));
    }
    Ok(name.to_owned())
}

fn checked_criteria(criteria: Vec<Criterion>) -> Result<Vec<Criterion>, AppError> {
    criteria
        .into_iter()
        .map(|mut rule| {
            rule.keyword = rule.keyword.trim().to_uppercase();
            if rule.keyword.is_empty() {
                return Err(AppError::invalid("A group's rule needs a keyword."));
            }
            Ok(rule)
        })
        .collect()
}

fn checked_colour(colour: Option<String>) -> Result<Option<String>, AppError> {
    match colour.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(text)
            if text.len() == 7
                && text.starts_with('#')
                && text[1..].chars().all(|c| c.is_ascii_hexdigit()) =>
        {
            Ok(Some(text.to_lowercase()))
        }
        Some(text) => Err(AppError::invalid(format!(
            "{text} is not a colour. A colour is written like #3366cc."
        ))),
    }
}

fn group_report(open: &Open, step: Option<Step>) -> Result<GroupReport, AppError> {
    let mut ids: Vec<u64> = step
        .iter()
        .flat_map(|step| &step.changes)
        .filter(|c| c.kind == GROUP_KIND && c.effect == Effect::Created)
        .filter_map(|c| c.id.parse().ok())
        .collect();
    ids.sort_unstable();
    Ok(GroupReport {
        done: step.is_some(),
        label: step.map(|s| s.label),
        ids,
        state: open.state()?,
    })
}

/// Stores one group again, as one step of undo.
fn store(open: &mut Open, id: u64, record: GroupRecord, label: String) -> Result<GroupReport, AppError> {
    let step = run(open, |file| {
        file.edit("group.update", &label, |edit| put(edit, id, &record))
    })?;
    group_report(open, step)
}

/// Gives the samples that were just added the gates of every live group
/// they fit. It runs in the same step as the command that adds them.
#[derive(Debug)]
pub(crate) struct JoinLiveGroups {
    /// The content identities of the samples that were just added.
    pub(crate) sources: HashSet<String>,
}

impl Command for JoinLiveGroups {
    fn kind(&self) -> &str {
        "group.join"
    }

    fn label(&self) -> String {
        "Add samples to their groups".to_owned()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        let mut groups = Vec::new();
        for id in edit.ids(GROUP_KIND)? {
            if let Some(bytes) = edit.get(GROUP_KIND, &id)? {
                let record: GroupRecord = serde_json::from_slice(&bytes)?;
                if record.live && !record.criteria.is_empty() {
                    groups.push((id, record, Vec::new()));
                }
            }
        }
        if groups.is_empty() {
            return Ok(());
        }
        for id in edit.ids(SAMPLE_KIND)? {
            let (Ok(number), Some(bytes)) = (id.parse::<u64>(), edit.get(SAMPLE_KIND, &id)?) else {
                continue;
            };
            let sample: SampleRecord = serde_json::from_slice(&bytes)?;
            if !self.sources.contains(&sample.source) {
                continue;
            }
            for (_, record, joined) in &mut groups {
                if record.holds(number, &sample) {
                    joined.push(id.clone());
                }
            }
        }
        for (id, record, joined) in groups {
            if joined.is_empty() {
                continue;
            }
            // Added next to what the sample has: a sample that fits two
            // groups gets the gates of both.
            let copy = CopyGatesTo {
                copy: CopyTree {
                    from: format!("group:{id}"),
                    to: joined,
                    replace: false,
                    scales: true,
                },
                via: Via::Joined { group: record.name },
            };
            copy.apply(edit)?;
        }
        Ok(())
    }
}

impl Session {
    /// The workspace's groups, in the order they were made.
    pub fn groups(&self) -> Result<Vec<GroupRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(stored(open)?
            .into_iter()
            .map(|(id, record)| GroupRow {
                id,
                members: record.members(&open.samples),
                gates: open
                    .model
                    .tree(&tree_key(id))
                    .map_or(0, |tree| tree.populations().count()),
                name: record.name,
                live: record.live,
                synchronized: record.synchronized,
                colour: record.colour,
                criteria: record.criteria,
            })
            .collect())
    }

    /// The keywords a group's rule can name: the ones the sample list
    /// keeps and at least one sample has, then `NAME` for the file's name.
    pub fn group_keywords(&self) -> Result<Vec<KeywordRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let mut values: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
        for sample in open.samples.values() {
            for (keyword, value) in sample.known_keywords() {
                values.entry(keyword).or_default().insert(value);
            }
        }
        let names: BTreeSet<&str> = open.samples.values().map(|s| s.name.as_str()).collect();
        let mut rows: Vec<KeywordRow> = values
            .into_iter()
            .map(|(keyword, values)| KeywordRow {
                keyword,
                values: values.len(),
            })
            .collect();
        rows.push(KeywordRow {
            keyword: NAME_KEYWORD.to_owned(),
            values: names.len(),
        });
        Ok(rows)
    }

    /// Makes a group, as one step of undo.
    pub fn create_group(&self, arguments: CreateGroup) -> Result<GroupReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let record = GroupRecord {
            v: 1,
            name: checked_name(&arguments.name, &stored(open)?, None)?,
            live: arguments.live,
            synchronized: false,
            colour: checked_colour(arguments.colour)?,
            criteria: checked_criteria(arguments.criteria)?,
            included: arguments
                .samples
                .into_iter()
                .filter(|id| open.samples.contains_key(id))
                .collect(),
            excluded: BTreeSet::new(),
        };
        let record = settled(record, &open.samples);
        let label = format!("Create group {}", record.name);
        let step = run(open, |file| {
            file.edit("group.create", &label, |edit| {
                let id = edit.new_id();
                put(edit, id, &record)
            })
        })?;
        group_report(open, step)
    }

    /// Changes a group's name, rules, colour or flags, as one step of undo.
    pub fn update_group(&self, arguments: UpdateGroup) -> Result<GroupReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let groups = stored(open)?;
        let old = groups
            .get(&arguments.group)
            .ok_or_else(|| no_group(arguments.group))?;
        let mut record = old.clone();
        if let Some(name) = &arguments.name {
            record.name = checked_name(name, &groups, Some(arguments.group))?;
        }
        if let Some(live) = arguments.live {
            record.live = live;
        }
        if let Some(synchronized) = arguments.synchronized {
            record.synchronized = synchronized;
        }
        if let Some(criteria) = arguments.criteria {
            record.criteria = checked_criteria(criteria)?;
        }
        if arguments.colour.is_some() {
            record.colour = checked_colour(arguments.colour)?;
        }
        let record = settled(record, &open.samples);
        if record == *old {
            return group_report(open, None);
        }
        let label = if record.name == old.name {
            format!("Change group {}", record.name)
        } else {
            format!("Rename group {} to {}", old.name, record.name)
        };
        store(open, arguments.group, record, label)
    }

    /// Removes a group and the gates it holds itself, as one step of undo.
    /// Its samples and their gates stay.
    pub fn remove_group(&self, arguments: &GroupArgs) -> Result<GroupReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let id = arguments.group;
        let record = stored(open)?.remove(&id).ok_or_else(|| no_group(id))?;
        let label = format!("Remove group {}", record.name);
        let step = run(open, |file| {
            file.edit("group.remove", &label, |edit| {
                edit.delete(GROUP_KIND, &id.to_string())?;
                RemoveTree { tree: tree_key(id) }.apply(edit)
            })
        })?;
        group_report(open, step)
    }

    /// Puts samples into a group by hand, as one step of undo.
    pub fn add_to_group(&self, arguments: &GroupSamples) -> Result<GroupReport, AppError> {
        self.move_samples(arguments, true)
    }

    /// Takes samples out of a group, as one step of undo. The samples stay
    /// in the workspace and keep their gates.
    pub fn remove_from_group(&self, arguments: &GroupSamples) -> Result<GroupReport, AppError> {
        self.move_samples(arguments, false)
    }

    fn move_samples(&self, arguments: &GroupSamples, into: bool) -> Result<GroupReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let old = stored(open)?
            .remove(&arguments.group)
            .ok_or_else(|| no_group(arguments.group))?;
        let mut record = old.clone();
        let mut moved = 0usize;
        for id in &arguments.samples {
            let Some(sample) = open.samples.get(id) else {
                continue;
            };
            if record.holds(*id, sample) == into {
                continue;
            }
            moved += 1;
            if into {
                record.excluded.remove(id);
                record.included.insert(*id);
            } else {
                record.included.remove(id);
                if record.live && record.fits(sample) {
                    record.excluded.insert(*id);
                }
            }
        }
        if moved == 0 {
            return group_report(open, None);
        }
        let samples = if moved == 1 { "sample" } else { "samples" };
        let label = if into {
            format!("Add {moved} {samples} to group {}", record.name)
        } else {
            format!("Remove {moved} {samples} from group {}", record.name)
        };
        store(open, arguments.group, record, label)
    }

    /// Makes one live group for each value the samples have for a keyword,
    /// as one step of undo. A value whose name is taken is left out.
    pub fn groups_by_keyword(&self, arguments: &ByKeyword) -> Result<GroupReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let keyword = arguments.keyword.trim().to_uppercase();
        let values: BTreeSet<&str> = open
            .samples
            .values()
            .filter_map(|sample| {
                if keyword == NAME_KEYWORD {
                    Some(sample.name.as_str())
                } else {
                    sample.value(&keyword)
                }
            })
            .filter(|value| !value.trim().is_empty())
            .collect();
        if values.is_empty() {
            return Err(AppError::invalid(format!(
                "No sample has a value for the keyword {keyword}."
            )));
        }
        if values.len() > MAX_GROUPS_PER_KEYWORD {
            return Err(AppError::invalid(format!(
                "The samples have {} different values for {keyword}, which is too many to make a group \
                 for each.",
                values.len()
            )));
        }
        let mut groups = stored(open)?;
        let mut records = Vec::new();
        for value in values {
            let Ok(name) = checked_name(value, &groups, None) else {
                continue;
            };
            let record = GroupRecord {
                v: 1,
                name,
                live: true,
                synchronized: false,
                colour: None,
                criteria: vec![Criterion {
                    connector: Connector::And,
                    keyword: keyword.clone(),
                    test: Test::Equals,
                    value: value.to_owned(),
                }],
                included: BTreeSet::new(),
                excluded: BTreeSet::new(),
            };
            // The id is only for the name check of the values that follow.
            groups.insert(u64::MAX - records.len() as u64, record.clone());
            records.push(record);
        }
        if records.is_empty() {
            return group_report(open, None);
        }
        let label = match records.as_slice() {
            [one] => format!("Create group {}", one.name),
            many => format!("Create {} groups from {keyword}", many.len()),
        };
        let step = run(open, |file| {
            file.edit("group.create", &label, |edit| {
                records.iter().try_for_each(|record| {
                    let id = edit.new_id();
                    put(edit, id, record)
                })
            })
        })?;
        group_report(open, step)
    }

    /// Applies gates to a group, as one step of undo: a sample's gates and
    /// scales become the group's own and replace the gates of every
    /// member. Without a sample, the group's own gates are applied again.
    pub fn apply_group(&self, arguments: &ApplyGroup) -> Result<GateReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let record = stored(open)?
            .remove(&arguments.group)
            .ok_or_else(|| no_group(arguments.group))?;
        let own = tree_key(arguments.group);
        let mut to: Vec<String> = record.members(&open.samples).iter().map(u64::to_string).collect();
        let from = match arguments.from {
            Some(sample) if open.samples.contains_key(&sample) => {
                to.insert(0, own);
                sample.to_string()
            }
            Some(sample) => {
                return Err(AppError::not_found(format!(
                    "The workspace has no sample {sample}."
                )));
            }
            None => own,
        };
        // A batch, so that the step is named after the group: the copy's
        // own label would count the group's tree as a sample.
        let batch = Batch::new(
            format!("Apply gates to group {}", record.name),
            vec![Box::new(CopyGatesTo {
                copy: CopyTree {
                    from,
                    to,
                    replace: true,
                    scales: true,
                },
                via: Via::Group {
                    group: record.name.clone(),
                },
            })],
        );
        let step = run(open, |file| file.execute(&batch))?;
        gate_report(open, step)
    }
}

/// A non-live group has no rules at work: the samples that fit them when
/// the rules are set become members by hand.
fn settled(mut record: GroupRecord, samples: &BTreeMap<u64, SampleRecord>) -> GroupRecord {
    if !record.live {
        let fitting: Vec<u64> = samples
            .iter()
            .filter(|(id, sample)| record.fits(sample) && !record.excluded.contains(*id))
            .map(|(id, _)| *id)
            .collect();
        record.included.extend(fitting);
        record.excluded.clear();
    }
    record
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn sample(name: &str, plate: &str) -> SampleRecord {
        SampleRecord {
            v: 1,
            path: format!("/data/{name}"),
            name: name.to_owned(),
            source: name.to_owned(),
            bytes: 1,
            events: 1,
            panel: "p".to_owned(),
            keywords: BTreeMap::from([("$PLATEID".to_owned(), plate.to_owned())]),
            edited: BTreeMap::new(),
        }
    }

    fn rule(connector: Connector, keyword: &str, test: Test, value: &str) -> Criterion {
        Criterion {
            connector,
            keyword: keyword.to_owned(),
            test,
            value: value.to_owned(),
        }
    }

    fn group(live: bool, criteria: Vec<Criterion>) -> GroupRecord {
        GroupRecord {
            v: 1,
            name: "g".to_owned(),
            live,
            synchronized: false,
            colour: None,
            criteria,
            included: BTreeSet::new(),
            excluded: BTreeSet::new(),
        }
    }

    #[test]
    fn rules_ignore_case_and_join_left_to_right() {
        let a = sample("A01 comp.fcs", "Plate 1");
        let both = group(
            true,
            vec![
                rule(Connector::And, "name", Test::Contains, "COMP"),
                rule(Connector::And, "$PLATEID", Test::Equals, "plate 2"),
                rule(Connector::Or, "$PLATEID", Test::EndsWith, "1"),
            ],
        );
        // (contains and equals) or ends with: false and false, or true.
        assert!(both.fits(&a));
        let missing = group(true, vec![rule(Connector::And, "$SRC", Test::DoesNotEqual, "x")]);
        assert!(!missing.fits(&a));
        assert!(!group(true, Vec::new()).fits(&a));
    }

    #[test]
    fn hand_picks_win_over_rules() {
        let a = sample("a.fcs", "P1");
        let mut live = group(true, vec![rule(Connector::And, "$PLATEID", Test::Equals, "P1")]);
        assert!(live.holds(1, &a));
        live.excluded.insert(1);
        assert!(!live.holds(1, &a));
        let mut plain = group(false, live.criteria.clone());
        assert!(!plain.holds(1, &a));
        plain.included.insert(1);
        assert!(plain.holds(1, &a));
    }

    #[test]
    fn a_plain_group_keeps_the_samples_that_fit_when_its_rules_are_set() {
        let samples = BTreeMap::from([(1, sample("a.fcs", "P1")), (2, sample("b.fcs", "P2"))]);
        let record = settled(
            group(false, vec![rule(Connector::And, "$PLATEID", Test::Equals, "P1")]),
            &samples,
        );
        assert_eq!(record.members(&samples), vec![1]);
    }

    #[test]
    fn colours_are_checked() {
        assert_eq!(
            checked_colour(Some("#AABBCC".into())).unwrap(),
            Some("#aabbcc".into())
        );
        assert_eq!(checked_colour(Some(String::new())).unwrap(), None);
        assert!(checked_colour(Some("red".into())).is_err());
    }
}
