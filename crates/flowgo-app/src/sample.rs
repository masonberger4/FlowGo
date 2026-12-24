//! Samples: the FCS files of a workspace, as objects in the journal.
//!
//! A workspace stores two kinds of object for its samples:
//!
//! * `sample`, one per FCS data set, keyed by a number that is never reused.
//!   It holds where the file is, what identifies its content, and a handful
//!   of keywords the sample list shows. It does not copy the file's keywords:
//!   a BD FACSDiscover A8 file carries 376 KB of them, which is what makes a
//!   FlowJo workspace of one plate 47 MB.
//! * `panel`, one per distinct parameter list, keyed by a hash of its
//!   content. The 96 files of a plate share one panel, so the parameter names
//!   are stored once.
//!
//! Other features store their own objects under their own kinds and refer to
//! a sample by its id.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use flowgo_cache::SourceId;
use flowgo_fcs::{FcsFile, Parameter};
use flowgo_journal::{Command, CommandError, Edit};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{AppError, file_name};

/// The journal kind of a sample object.
pub const SAMPLE_KIND: &str = "sample";
/// The journal kind of a panel object.
pub const PANEL_KIND: &str = "panel";

/// The keywords copied into a sample object, in the order they are tried.
/// Everything else stays in the FCS file and is read from there when asked.
const KEPT_KEYWORDS: &[&str] = &[
    "$FIL",
    "$WELLID",
    "WELL ID",
    "$PLATEID",
    "$PLATENAME",
    "PLATE NAME",
    "$CYT",
    "$DATE",
    "$BTIM",
    "$SRC",
    "$SMNO",
    "TUBE NAME",
    "EXPERIMENT NAME",
];

/// The longest keyword value a sample object keeps, in bytes.
const KEPT_VALUE_BYTES: usize = 200;

/// The folders below a dropped folder that are searched for FCS files.
const MAX_FOLDER_DEPTH: usize = 12;

/// What a workspace stores for one FCS data set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleRecord {
    /// The version of this record's layout. Currently 1.
    pub v: u32,
    /// The FCS file, as an absolute path.
    pub path: String,
    /// The file's name without its folder.
    pub name: String,
    /// The content identity of the data set, as the event cache computes it.
    /// It stays the same when the file is moved or renamed.
    pub source: String,
    /// The file's size in bytes.
    pub bytes: u64,
    /// The number of events.
    pub events: u64,
    /// The id of the `panel` object that lists this sample's parameters.
    pub panel: String,
    /// The few keywords the sample list shows, by upper-case name.
    #[serde(default)]
    pub keywords: BTreeMap<String, String>,
    /// Keywords set in the workspace, by name as the person wrote it. Each
    /// takes the place of the file's keyword of the same name, compared
    /// without regard to case, or adds one the file does not have. The FCS
    /// file itself is never changed (see [`crate::keywords`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub edited: BTreeMap<String, String>,
}

impl SampleRecord {
    fn keyword(&self, names: &[&str]) -> Option<&str> {
        names.iter().find_map(|name| self.value(name))
    }

    /// The workspace's edit of a keyword, by its name in any case.
    pub fn edit_of(&self, name: &str) -> Option<(&str, &str)> {
        self.edited
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// The value of a keyword the sample list keeps, or that the workspace
    /// set, by its upper-case name. A workspace edit wins.
    pub fn value(&self, upper: &str) -> Option<&str> {
        match self.edit_of(upper) {
            Some((_, value)) => Some(value),
            None => self.keywords.get(upper).map(String::as_str),
        }
    }

    /// Every keyword [`value`](Self::value) can give, by upper-case name.
    pub fn known_keywords(&self) -> BTreeMap<String, &str> {
        let mut all: BTreeMap<String, &str> = self
            .keywords
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str()))
            .collect();
        for (key, value) in &self.edited {
            all.insert(key.to_uppercase(), value);
        }
        all
    }

    /// What the workspace says the sample holds: the keywords set in it, by
    /// name, but for the ones that instruments write, such as `$FIL`. A
    /// plate map gives a plate's samples theirs ([`crate::platemap`]).
    pub fn labels(&self) -> BTreeMap<String, String> {
        self.edited
            .iter()
            .filter(|(name, _)| {
                let name = name.to_uppercase();
                !name.starts_with('$') && !KEPT_KEYWORDS.contains(&name.as_str())
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }

    /// The well the sample was recorded from, when the file names one.
    pub fn well(&self) -> Option<&str> {
        self.keyword(&["$WELLID", "WELL ID"])
    }

    /// How a step of the history names this sample: its file name without
    /// the extension, with the well in front when the name does not hold
    /// it. A plate's name is left out, since instruments give every plate
    /// the same one.
    pub fn place(&self) -> String {
        let name = match self.name.rsplit_once('.') {
            Some((stem, extension)) if extension.eq_ignore_ascii_case("fcs") && !stem.is_empty() => stem,
            _ => self.name.as_str(),
        };
        match self.well() {
            Some(well) if !well.is_empty() && !name.contains(well) => format!("{well}, {name}"),
            _ => name.to_owned(),
        }
    }

    /// The plate the sample was recorded from, when the file names one.
    pub fn plate(&self) -> Option<&str> {
        self.keyword(&["$PLATEID", "$PLATENAME", "PLATE NAME"])
    }

    /// The cytometer that recorded the sample, from `$CYT`.
    pub fn cytometer(&self) -> Option<&str> {
        self.keyword(&["$CYT"])
    }

    /// The acquisition date, from `$DATE`, as the file wrote it.
    pub fn date(&self) -> Option<&str> {
        self.keyword(&["$DATE"])
    }
}

/// One parameter of a panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelParameter {
    /// The short name, from `$PnN`.
    pub name: String,
    /// The longer label, from `$PnS`, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// `$PnR`: one more than the largest value the parameter can hold.
    pub range: f64,
}

/// A parameter list shared by every sample recorded with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelRecord {
    /// The version of this record's layout. Currently 1.
    pub v: u32,
    /// The parameters, in the order the FCS file stores them.
    pub parameters: Vec<PanelParameter>,
}

impl PanelRecord {
    fn of(parameters: &[Parameter]) -> PanelRecord {
        PanelRecord {
            v: 1,
            parameters: parameters
                .iter()
                .map(|p| PanelParameter {
                    name: p.name.clone(),
                    label: p.label.clone(),
                    range: p.range,
                })
                .collect(),
        }
    }

    /// The panel's bytes in the workspace and the id they are stored under.
    /// Equal panels give equal bytes and so the same id.
    pub(crate) fn encode(&self) -> Result<(String, Vec<u8>), AppError> {
        let bytes = serde_json::to_vec(self)?;
        let digest = Sha256::digest(&bytes);
        let id = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
        Ok((id, bytes))
    }
}

/// An FCS file that was opened and found readable, ready to be added.
#[derive(Debug, Clone)]
pub struct Inspected {
    /// The sample object, with `panel` already set.
    pub sample: SampleRecord,
    /// The panel's stored bytes.
    pub panel_bytes: Vec<u8>,
}

/// Opens an FCS file and reads what a workspace keeps about it. No events
/// are read apart from the two short blocks the content identity needs.
pub fn inspect(path: &Path) -> Result<Inspected, AppError> {
    let text = path
        .to_str()
        .ok_or_else(|| AppError::invalid(format!("{} has a name FlowGo cannot store.", path.display())))?;
    let file = FcsFile::open(path).map_err(|e| AppError::fcs(path, &e))?;
    let source = SourceId::of(&file)?;
    let (panel, panel_bytes) = PanelRecord::of(file.parameters()).encode()?;

    let mut keywords = BTreeMap::new();
    for name in KEPT_KEYWORDS {
        // A keyword that cannot be decoded is not worth failing the file for.
        if let Ok(Some(value)) = file.keyword(name) {
            let value = value.trim();
            if !value.is_empty() {
                keywords.insert((*name).to_owned(), clip(value, KEPT_VALUE_BYTES).to_owned());
            }
        }
    }

    Ok(Inspected {
        sample: SampleRecord {
            v: 1,
            path: text.to_owned(),
            name: file_name(path),
            source: source.to_hex(),
            bytes: file.file_size(),
            events: file.event_count(),
            panel,
            keywords,
            edited: BTreeMap::new(),
        },
        panel_bytes,
    })
}

/// The start of `text`, at most `max` bytes long, cut between characters.
fn clip(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Turns what was picked or dropped into a list of FCS files: a file stands
/// for itself, and a folder for every `.fcs` file in it and below it, sorted
/// by name. Returns the files and the paths that could not be read.
pub fn expand(paths: &[PathBuf]) -> (Vec<PathBuf>, Vec<(PathBuf, String)>) {
    let mut files = Vec::new();
    let mut failed = Vec::new();
    for path in paths {
        match fs::metadata(path) {
            Ok(meta) if meta.is_dir() => walk(path, 0, &mut files, &mut failed),
            Ok(_) => files.push(path.clone()),
            Err(e) => failed.push((path.clone(), format!("It could not be opened: {e}"))),
        }
    }
    (files, failed)
}

fn walk(dir: &Path, depth: usize, files: &mut Vec<PathBuf>, failed: &mut Vec<(PathBuf, String)>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            failed.push((dir.to_path_buf(), format!("The folder could not be read: {e}")));
            return;
        }
    };
    let mut found: Vec<(PathBuf, bool)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            // `metadata` follows links, so a link to a folder is walked and a
            // loop of links ends at the depth limit.
            let path = entry.path();
            let is_dir = fs::metadata(&path).ok()?.is_dir();
            Some((path, is_dir))
        })
        .collect();
    found.sort();
    for (path, is_dir) in found {
        if is_dir {
            if depth < MAX_FOLDER_DEPTH {
                walk(&path, depth + 1, files, failed);
            }
        } else if is_fcs(&path) {
            files.push(path);
        }
    }
}

fn is_fcs(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("fcs"))
}

/// Adds samples to the workspace, as one step of undo.
#[derive(Debug)]
pub struct AddSamples {
    /// The files to add. The caller has already left out files whose content
    /// is in the workspace.
    pub items: Vec<Inspected>,
}

impl Command for AddSamples {
    fn kind(&self) -> &str {
        "sample.add"
    }

    fn label(&self) -> String {
        match self.items.as_slice() {
            [one] => format!("Add sample {}", one.sample.name),
            many => format!("Add {} samples", many.len()),
        }
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        for item in &self.items {
            if !edit.contains(PANEL_KIND, &item.sample.panel)? {
                edit.put(PANEL_KIND, &item.sample.panel, &item.panel_bytes)?;
            }
            let id = edit.new_id().to_string();
            edit.put(SAMPLE_KIND, &id, &serde_json::to_vec(&item.sample)?)?;
        }
        Ok(())
    }
}

/// Removes samples from the workspace, as one step of undo. The FCS files
/// are not touched.
#[derive(Debug)]
pub struct RemoveSamples {
    /// The ids of the samples to remove.
    pub ids: Vec<u64>,
    /// The name of the sample, when there is only one, for the label.
    pub single_name: Option<String>,
}

impl Command for RemoveSamples {
    fn kind(&self) -> &str {
        "sample.remove"
    }

    fn label(&self) -> String {
        match (&self.single_name, self.ids.len()) {
            (Some(name), 1) => format!("Remove sample {name}"),
            (_, count) => format!("Remove {count} samples"),
        }
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        for id in &self.ids {
            edit.delete(SAMPLE_KIND, &id.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_cuts_between_characters() {
        assert_eq!(clip("abc", 5), "abc");
        assert_eq!(clip("abcdef", 3), "abc");
        // "é" is two bytes, so a cut in its middle moves back.
        assert_eq!(clip("aé", 2), "a");
    }

    #[test]
    fn equal_panels_share_an_id() {
        let one = PanelRecord {
            v: 1,
            parameters: vec![PanelParameter {
                name: "FSC-A".into(),
                label: None,
                range: 262_144.0,
            }],
        };
        let mut other = one.clone();
        assert_eq!(one.encode().unwrap().0, other.encode().unwrap().0);
        other.parameters[0].name = "SSC-A".into();
        assert_ne!(one.encode().unwrap().0, other.encode().unwrap().0);
    }

    #[test]
    fn labels_name_one_sample_and_count_many() {
        let remove = RemoveSamples {
            ids: vec![4],
            single_name: Some("A01.fcs".into()),
        };
        assert_eq!(remove.label(), "Remove sample A01.fcs");
        let remove = RemoveSamples {
            ids: vec![4, 5, 6],
            single_name: None,
        };
        assert_eq!(remove.label(), "Remove 3 samples");
    }
}
