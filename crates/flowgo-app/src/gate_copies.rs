//! Where a copied gate came from: a record kept with every gate that is
//! given to a sample or a group instead of being placed there.
//!
//! One object of kind [`GATE_COPY_KIND`] goes with each copy, under the key
//! of its population and in the same step of undo. It says how the gate was
//! given, whose gate it is, and, when an automatic rule placed that one,
//! where the rule's own record is ([`AUTO_GATE_KIND`]). A copy of a copy
//! points at the first gate, so nothing has to follow a chain. The record
//! also holds a digest of the gate as it was given: whether the copy was
//! moved since is seen by comparing.
//!
//! A synchronized gate keeps its id when it changes, so its record is
//! written again each time it is set from another sample. Where a
//! population has both records, this one is the later.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use flowgo_analysis::{
    CopiedPopulation, CopyTree, NamedRule, POPULATION_KIND, StoredPopulation, SyncTree, population_key,
};
use flowgo_gate::{PopulationId, Rule};
use flowgo_journal::{Command, CommandError, Edit, WorkspaceFile};
use serde::{Deserialize, Serialize};

use crate::auto_record::{AUTO_GATE_KIND, AutoRecord};
use crate::error::AppError;
use crate::sample::{SAMPLE_KIND, SampleRecord};

/// The kind of the record kept with a copied gate.
pub const GATE_COPY_KIND: &str = "gate.copy";

/// How a gate was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub(crate) enum Via {
    /// One sample's gates applied to others.
    Applied,
    /// Gates applied to a group.
    Group { group: String },
    /// A group's gates, when the sample was added.
    Joined { group: String },
    /// Synchronized with another sample of a group.
    Synchronized { group: String },
    /// A group's gates from a template.
    Template,
}

/// Whose gate a copy is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Origin {
    /// The sample the gate was copied from, as steps name it. Nothing when
    /// it was a group's or a template's own.
    #[serde(default)]
    pub(crate) sample: Option<String>,
    /// The template it came in with.
    #[serde(default)]
    pub(crate) template: Option<String>,
    /// The key of the record of the rule that placed it.
    #[serde(default)]
    pub(crate) auto: Option<String>,
    /// The sample the rule placed it on.
    #[serde(default)]
    pub(crate) placed_on: Option<String>,
    /// Whether it was changed after the rule placed it and before it was
    /// copied.
    #[serde(default)]
    pub(crate) changed: bool,
}

/// The record of one copied gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CopyRecord {
    #[serde(flatten)]
    pub(crate) via: Via,
    #[serde(flatten)]
    pub(crate) origin: Origin,
    /// The digest of the gate as it was given.
    gate: String,
}

/// A digest of a gate and the names of its parameters (FNV-1a, 64 bits). It
/// is stored, so it must stay as it is, and so must the bytes of a rule:
/// another way of writing them would make every copy look changed.
fn digest(rule: &NamedRule) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut take = |bytes: &[u8]| {
        for byte in bytes {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for name in rule.parameters() {
        take(name.as_bytes());
        take(&[0]);
    }
    take(&rule.rule().to_bytes());
    format!("{hash:016x}")
}

impl CopyRecord {
    /// Whether the stored gate is still the one that was given.
    pub(crate) fn still(&self, stored: &StoredPopulation) -> bool {
        digest(&stored.rule) == self.gate
    }
}

/// Whose gate a population is, from the records kept with it: its own, or
/// the one it is an unchanged copy of. `place` names its sample.
fn origin(
    stored: &StoredPopulation,
    key: &str,
    place: Option<&str>,
    copy: Option<&[u8]>,
    auto: Option<&[u8]>,
) -> Origin {
    // A record this FlowGo cannot read says nothing about the copy.
    if let Some(record) = copy.and_then(|bytes| serde_json::from_slice::<CopyRecord>(bytes).ok()) {
        if record.still(stored) {
            return record.origin;
        }
        return Origin {
            sample: place.map(str::to_owned),
            template: None,
            changed: record.origin.auto.is_some(),
            ..record.origin
        };
    }
    Origin {
        sample: place.map(str::to_owned),
        template: None,
        auto: auto.map(|_| key.to_owned()),
        placed_on: auto.and(place).map(str::to_owned),
        changed: auto
            .and_then(|bytes| serde_json::from_slice::<AutoRecord>(bytes).ok())
            .is_some_and(|record| !record.still(stored)),
    }
}

/// Keeps a record with each copy that is a gate. A boolean population has
/// no place of its own to explain.
fn keep(edit: &mut Edit<'_>, from: &str, made: &[CopiedPopulation], via: &Via) -> Result<(), CommandError> {
    let place = match edit.get(SAMPLE_KIND, from)? {
        Some(bytes) => Some(serde_json::from_slice::<SampleRecord>(&bytes)?.place()),
        None => None,
    };
    // One record serves every copy of the same gate.
    let mut records: BTreeMap<PopulationId, Option<Vec<u8>>> = BTreeMap::new();
    for copied in made {
        if let Entry::Vacant(slot) = records.entry(copied.source) {
            let key = population_key(from, copied.source);
            let stored = edit
                .get(POPULATION_KIND, &key)?
                .and_then(|bytes| StoredPopulation::from_bytes(&bytes).ok())
                .filter(|stored| matches!(stored.rule.rule(), Rule::Gate(_)));
            let record = match stored {
                Some(stored) => {
                    let (copy, auto) = (edit.get(GATE_COPY_KIND, &key)?, edit.get(AUTO_GATE_KIND, &key)?);
                    Some(serde_json::to_vec(&CopyRecord {
                        via: via.clone(),
                        origin: origin(&stored, &key, place.as_deref(), copy.as_deref(), auto.as_deref()),
                        gate: digest(&stored.rule),
                    })?)
                }
                None => None,
            };
            slot.insert(record);
        }
        if let Some(Some(record)) = records.get(&copied.source) {
            edit.put(GATE_COPY_KIND, &population_key(&copied.tree, copied.id), record)?;
        }
    }
    Ok(())
}

/// [`CopyTree`], with a record kept with each copy.
#[derive(Debug, Clone)]
pub(crate) struct CopyGatesTo {
    pub(crate) copy: CopyTree,
    pub(crate) via: Via,
}

impl Command for CopyGatesTo {
    fn kind(&self) -> &str {
        self.copy.kind()
    }

    fn label(&self) -> String {
        self.copy.label()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        let made = self.copy.copy(edit)?;
        keep(edit, &self.copy.from, &made, &self.via)
    }
}

/// [`SyncTree`], with a record kept with each gate it adds or changes.
#[derive(Debug, Clone)]
pub(crate) struct SyncGates {
    pub(crate) sync: SyncTree,
    /// The group's name.
    pub(crate) name: String,
}

impl Command for SyncGates {
    fn kind(&self) -> &str {
        self.sync.kind()
    }

    fn label(&self) -> String {
        self.sync.label()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        let made = self.sync.sync(edit)?;
        let via = Via::Synchronized {
            group: self.name.clone(),
        };
        keep(edit, &self.sync.from, &made, &via)
    }
}

/// A record a template keeps: its kind, its key and its bytes.
type Kept = (&'static str, String, Vec<u8>);

/// What a template keeps with one gate of a group: its record, and that of
/// the rule behind it, under the kinds and keys they have in `file`. The
/// names of samples stay behind. `template` is the name to give the gate's
/// source, when a workspace starts from one.
pub(crate) fn for_template(
    file: &WorkspaceFile,
    key: &str,
    bytes: &[u8],
    template: Option<&str>,
) -> Result<Vec<Kept>, AppError> {
    let Ok(stored) = StoredPopulation::from_bytes(bytes) else {
        return Ok(Vec::new());
    };
    if !matches!(stored.rule.rule(), Rule::Gate(_)) {
        return Ok(Vec::new());
    }
    let (copy, auto) = (file.get(GATE_COPY_KIND, key)?, file.get(AUTO_GATE_KIND, key)?);
    let origin = Origin {
        sample: None,
        placed_on: None,
        template: template.map(str::to_owned),
        ..origin(&stored, key, None, copy.as_deref(), auto.as_deref())
    };
    let mut kept = Vec::new();
    if let Some(auto) = &origin.auto
        && let Some(record) = file.get(AUTO_GATE_KIND, auto)?
    {
        kept.push((AUTO_GATE_KIND, auto.clone(), record));
    }
    let record = CopyRecord {
        via: Via::Template,
        origin,
        gate: digest(&stored.rule),
    };
    let record = serde_json::to_vec(&record)
        .map_err(|_| AppError::new("damaged", "The record of a copied gate cannot be written."))?;
    kept.push((GATE_COPY_KIND, key.to_owned(), record));
    Ok(kept)
}

/// Whether a population is a copy with a record.
pub(crate) fn is_copy(file: &WorkspaceFile, tree: &str, id: PopulationId) -> Result<bool, AppError> {
    Ok(file.contains(GATE_COPY_KIND, &population_key(tree, id))?)
}

/// The record of a copied gate, when the population has one.
pub(crate) fn stored_copy(file: &WorkspaceFile, key: &str) -> Result<Option<CopyRecord>, AppError> {
    // One that cannot be read is as good as none: the gate itself is whole.
    Ok(file
        .get(GATE_COPY_KIND, key)?
        .and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

impl CopyRecord {
    /// How the gate got here, in a sentence or two.
    pub(crate) fn how(&self) -> String {
        let from = self.origin.sample.as_deref();
        let given = match (&self.via, from) {
            (Via::Applied, Some(from)) => {
                format!("The gate was copied from {from}, whose gates were applied to this sample.")
            }
            (Via::Applied, None) => "The gate was copied from another sample.".to_owned(),
            (Via::Group { group }, Some(from)) => {
                format!("The gate was copied from {from}, whose gates were applied to the group {group}.")
            }
            (Via::Group { group }, None) => {
                format!("The gate is the group {group}'s own, applied to its samples.")
            }
            (Via::Joined { group }, from) => {
                let whose = from.map_or_else(String::new, |from| format!(" The group has it from {from}."));
                format!(
                    "The gate is the group {group}'s, given to this sample when it was added to the workspace.{whose}"
                )
            }
            (Via::Synchronized { group }, Some(from)) => {
                format!(
                    "The group {group} keeps its gates the same on every sample, and this one was set from {from}."
                )
            }
            (Via::Synchronized { group }, None) => {
                format!("The group {group} keeps its gates the same on every sample.")
            }
            (Via::Template, _) => "The gate is a group's own.".to_owned(),
        };
        match &self.origin.template {
            Some(template) => format!("{given} It came into the workspace with the template {template}."),
            None => given,
        }
    }
}
