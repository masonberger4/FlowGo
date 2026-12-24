//! Keyword editing: a sample's FCS keywords, and keywords set in the
//! workspace.
//!
//! As in FlowJo, a keyword edited or added in the workspace changes only the
//! workspace: the FCS file is never written. An edit is kept in the sample's
//! own object ([`SampleRecord::edited`]), so setting a keyword on many
//! samples at once, and taking edits back, are single steps of undo.
//!
//! An edit takes the place of the file's keyword of the same name, compared
//! without regard to case, everywhere FlowGo reads that sample's keywords:
//! the sample list's well, plate and date, group rules, groups by keyword,
//! and the keywords a workspace saved for FlowJo writes for the sample.
//!
//! Keywords that say how the file's data is stored, and the file's
//! compensation matrix, cannot be edited: changing them in the workspace
//! would show values the data does not have.

use std::collections::BTreeMap;

use flowgo_fcs::FcsFile;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::sample::{SAMPLE_KIND, SampleRecord};
use crate::session::{Session, StepReport, report, run};

/// The longest keyword name, in characters.
const MAX_NAME_CHARS: usize = 100;
/// The longest value the workspace keeps for an edited keyword, in characters.
const MAX_VALUE_CHARS: usize = 4_000;
/// The most edited keywords one sample can carry.
pub(crate) const MAX_EDITS: usize = 500;
/// The longest value [`Session::sample_keywords`] gives, in bytes. A8 files
/// carry spillover and setup keywords of many kilobytes.
const SHOWN_VALUE_BYTES: usize = 2_000;

/// Keywords that cannot be edited, by upper-case name. `$Pn…` keywords are
/// checked apart from these.
const LOCKED: &[&str] = &[
    "$BEGINANALYSIS",
    "$BEGINDATA",
    "$BEGINSTEXT",
    "$BYTEORD",
    "$DATATYPE",
    "$ENDANALYSIS",
    "$ENDDATA",
    "$ENDSTEXT",
    "$MODE",
    "$NEXTDATA",
    "$PAR",
    "$TOT",
    "$SPILLOVER",
    "$SPILL",
    "SPILL",
    "SPILLOVER",
    "$COMP",
];

/// Whether a keyword says how the data is stored, and so cannot be edited.
pub fn is_locked(name: &str) -> bool {
    let upper = name.trim().to_uppercase();
    if LOCKED.contains(&upper.as_str()) {
        return true;
    }
    // $P1N, $P12R, $P3B and so on describe a parameter.
    upper
        .strip_prefix("$P")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// One keyword of a sample, for the interface.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KeywordEntry {
    /// The name, as the file or the edit writes it.
    pub name: String,
    /// The value FlowGo uses: the edit's when there is one.
    pub value: String,
    /// The file's own value, when the file has the keyword.
    pub file_value: Option<String>,
    /// Whether the workspace set this keyword.
    pub edited: bool,
    /// Whether the keyword cannot be edited.
    pub locked: bool,
    /// Whether `value` was cut to its first 2,000 bytes for showing.
    pub clipped: bool,
}

/// A sample's keywords, as `keywords.list` gives them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SampleKeywords {
    /// The sample.
    pub sample: u64,
    /// Whether the FCS file could be read. When it cannot, only the
    /// keywords the workspace keeps are listed.
    pub file_read: bool,
    /// Every keyword, the file's in the file's order, then the ones the
    /// workspace added.
    pub keywords: Vec<KeywordEntry>,
}

/// The arguments of `keywords.list`.
#[derive(Debug, Clone, Deserialize)]
pub struct ListKeywords {
    /// The sample.
    pub sample: u64,
}

/// The arguments of `keywords.set`.
#[derive(Debug, Clone, Deserialize)]
pub struct SetKeyword {
    /// The samples to set the keyword on.
    pub samples: Vec<u64>,
    /// The keyword's name.
    pub name: String,
    /// Its value.
    pub value: String,
}

/// The arguments of `keywords.revert`.
#[derive(Debug, Clone, Deserialize)]
pub struct RevertKeyword {
    /// The samples to take the edit back on.
    pub samples: Vec<u64>,
    /// The keyword's name, in any case.
    pub name: String,
}

fn clip(value: &str) -> (String, bool) {
    if value.len() <= SHOWN_VALUE_BYTES {
        return (value.to_owned(), false);
    }
    let mut end = SHOWN_VALUE_BYTES;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (value[..end].to_owned(), true)
}

pub(crate) fn checked_name(name: &str) -> Result<String, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::invalid("A keyword needs a name."));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(AppError::invalid(format!(
            "A keyword's name can be at most {MAX_NAME_CHARS} characters."
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(AppError::invalid(
            "A keyword's name cannot hold control characters.",
        ));
    }
    if is_locked(name) {
        return Err(AppError::invalid(format!(
            "{name} says how the file's data is stored, so it cannot be changed in the workspace."
        )));
    }
    Ok(name.to_owned())
}

pub(crate) fn checked_value(value: &str) -> Result<String, AppError> {
    if value.trim().is_empty() {
        return Err(AppError::invalid(
            "A keyword needs a value. To take an edit back, revert the keyword.",
        ));
    }
    if value.chars().count() > MAX_VALUE_CHARS {
        return Err(AppError::invalid(format!(
            "A keyword's value can be at most {MAX_VALUE_CHARS} characters."
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(AppError::invalid(
            "A keyword's value cannot hold control characters.",
        ));
    }
    Ok(value.to_owned())
}

/// The samples named, each once, in order; an id the workspace does not
/// have is an error.
fn chosen<'a>(
    samples: &'a BTreeMap<u64, SampleRecord>,
    ids: &[u64],
) -> Result<Vec<(u64, &'a SampleRecord)>, AppError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Err(AppError::invalid("Choose at least one sample."));
    }
    ids.into_iter()
        .map(|id| {
            samples
                .get(&id)
                .map(|record| (id, record))
                .ok_or_else(|| AppError::not_found(format!("The workspace has no sample {id}.")))
        })
        .collect()
}

pub(crate) fn on_what(changed: &[(u64, SampleRecord)]) -> String {
    match changed {
        [(_, one)] => one.name.clone(),
        many => format!("{} samples", many.len()),
    }
}

/// A sample's keywords: the file's, with the workspace's edits in their
/// place, then the keywords the workspace added.
pub fn list(id: u64, record: &SampleRecord) -> SampleKeywords {
    let mut keywords = Vec::new();
    let mut used = vec![false; record.edited.len()];
    let edits: Vec<(&String, &String)> = record.edited.iter().collect();
    let file = FcsFile::open(&record.path).ok();
    if let Some(file) = &file {
        for keyword in file.keywords().iter() {
            let Ok(Some(value)) = file.keyword(keyword.key) else {
                continue;
            };
            let edit = edits
                .iter()
                .position(|(name, _)| name.eq_ignore_ascii_case(keyword.key));
            if let Some(index) = edit {
                used[index] = true;
            }
            let (shown, clipped) = clip(edit.map_or(value.as_ref(), |i| edits[i].1.as_str()));
            keywords.push(KeywordEntry {
                name: keyword.key.to_owned(),
                value: shown,
                file_value: Some(clip(&value).0),
                edited: edit.is_some(),
                locked: is_locked(keyword.key),
                clipped,
            });
        }
    } else {
        // Without the file, the few keywords the workspace keeps.
        for (name, value) in &record.keywords {
            let edit = edits.iter().position(|(key, _)| key.eq_ignore_ascii_case(name));
            if let Some(index) = edit {
                used[index] = true;
            }
            keywords.push(KeywordEntry {
                name: name.clone(),
                value: edit.map_or(value.clone(), |i| edits[i].1.clone()),
                file_value: Some(value.clone()),
                edited: edit.is_some(),
                locked: is_locked(name),
                clipped: false,
            });
        }
    }
    for ((name, value), used) in edits.iter().zip(used) {
        if !used {
            keywords.push(KeywordEntry {
                name: (*name).clone(),
                value: (*value).clone(),
                file_value: None,
                edited: true,
                locked: false,
                clipped: false,
            });
        }
    }
    SampleKeywords {
        sample: id,
        file_read: file.is_some(),
        keywords,
    }
}

/// The keywords FlowJo copies into a workspace for a sample, from its FCS
/// file, with the workspace's edits in place of the file's values and
/// added keywords at the end.
pub fn with_edits(
    mut file: Vec<(String, String)>,
    edited: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    for (name, value) in edited {
        match file.iter_mut().find(|(key, _)| key.eq_ignore_ascii_case(name)) {
            Some(found) => found.1.clone_from(value),
            None => file.push((name.clone(), value.clone())),
        }
    }
    file
}

impl Session {
    /// A sample's keywords, read from its FCS file, with the workspace's
    /// edits.
    pub fn sample_keywords(&self, arguments: &ListKeywords) -> Result<SampleKeywords, AppError> {
        let record = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            open.samples.get(&arguments.sample).cloned().ok_or_else(|| {
                AppError::not_found(format!("The workspace has no sample {}.", arguments.sample))
            })?
        };
        Ok(list(arguments.sample, &record))
    }

    /// Sets a keyword on one or more samples, as one step of undo. A
    /// sample that already has that value from an edit is left as it is.
    pub fn set_keyword(&self, arguments: &SetKeyword) -> Result<StepReport, AppError> {
        let name = checked_name(&arguments.name)?;
        let value = checked_value(&arguments.value)?;
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let mut changed = Vec::new();
        for (id, record) in chosen(&open.samples, &arguments.samples)? {
            if record.edit_of(&name) == Some((name.as_str(), value.as_str())) {
                continue;
            }
            let mut record = record.clone();
            record.edited.retain(|key, _| !key.eq_ignore_ascii_case(&name));
            if record.edited.len() >= MAX_EDITS {
                return Err(AppError::invalid(format!(
                    "{} already has {MAX_EDITS} edited keywords.",
                    record.name
                )));
            }
            record.edited.insert(name.clone(), value.clone());
            changed.push((id, record));
        }
        let label = format!("Set keyword {name} on {}", on_what(&changed));
        store(open, "keywords.set", &label, changed)
    }

    /// Takes back the workspace's edit of a keyword on one or more samples,
    /// as one step of undo: the file's value shows again, or the keyword
    /// the workspace added goes away.
    pub fn revert_keyword(&self, arguments: &RevertKeyword) -> Result<StepReport, AppError> {
        let name = arguments.name.trim();
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let mut changed = Vec::new();
        for (id, record) in chosen(&open.samples, &arguments.samples)? {
            if record.edit_of(name).is_none() {
                continue;
            }
            let mut record = record.clone();
            record.edited.retain(|key, _| !key.eq_ignore_ascii_case(name));
            changed.push((id, record));
        }
        let label = format!("Revert keyword {name} on {}", on_what(&changed));
        store(open, "keywords.revert", &label, changed)
    }
}

/// Writes changed samples as one step of undo, or nothing when none changed.
pub(crate) fn store(
    open: &mut crate::session::Open,
    kind: &str,
    label: &str,
    changed: Vec<(u64, SampleRecord)>,
) -> Result<StepReport, AppError> {
    if changed.is_empty() {
        return report(open, None);
    }
    let mut encoded = Vec::with_capacity(changed.len());
    for (id, record) in &changed {
        let bytes = serde_json::to_vec(record).map_err(|e| AppError::internal(e.to_string()))?;
        encoded.push((id.to_string(), bytes));
    }
    let step = run(open, |file| {
        file.edit(kind, label, |edit| {
            for (id, bytes) in &encoded {
                edit.put(SAMPLE_KIND, id, bytes)?;
            }
            Ok(())
        })
    })?;
    report(open, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_layout_keywords_are_locked() {
        for name in ["$PAR", "$tot", "$P1N", "$P12R", "$SPILLOVER", " $BEGINDATA "] {
            assert!(is_locked(name), "{name}");
        }
        for name in ["$FIL", "$PLATEID", "TREATMENT", "$P", "$PROJ", "WELL ID"] {
            assert!(!is_locked(name), "{name}");
        }
    }

    #[test]
    fn names_and_values_are_checked() {
        assert!(checked_name("  ").is_err());
        assert!(checked_name("$P3N").is_err());
        assert!(checked_name("A\tB").is_err());
        assert_eq!(checked_name(" Treatment ").unwrap(), "Treatment");
        assert!(checked_value(" ").is_err());
        assert!(checked_value("a\nb").is_err());
        assert_eq!(checked_value("10 nM").unwrap(), "10 nM");
    }

    #[test]
    fn edits_replace_file_values_without_regard_to_case() {
        let file = vec![
            ("$FIL".to_owned(), "a.fcs".to_owned()),
            ("$WELLID".to_owned(), "A1".to_owned()),
        ];
        let edited = BTreeMap::from([
            ("$wellid".to_owned(), "B2".to_owned()),
            ("Treatment".to_owned(), "drug".to_owned()),
        ]);
        let out = with_edits(file, &edited);
        assert_eq!(
            out,
            vec![
                ("$FIL".to_owned(), "a.fcs".to_owned()),
                ("$WELLID".to_owned(), "B2".to_owned()),
                ("Treatment".to_owned(), "drug".to_owned()),
            ]
        );
    }

    #[test]
    fn long_values_are_clipped_on_a_character_boundary() {
        let value = "é".repeat(SHOWN_VALUE_BYTES);
        let (shown, clipped) = clip(&value);
        assert!(clipped);
        assert!(shown.len() <= SHOWN_VALUE_BYTES);
        assert_eq!(clip("short"), ("short".to_owned(), false));
    }
}
