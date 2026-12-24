//! Plate maps: what each well holds, set on a plate's samples in one step.
//!
//! A map comes as pasted text or as an Excel or CSV file
//! ([`crate::platemap_read`]). Each of its columns, such as the cell line,
//! the stain and the dose, becomes a keyword of the samples, kept in the
//! workspace like any edited keyword ([`crate::keywords`]). So groups,
//! tables and a workspace saved for FlowJo have it, and one undo takes a
//! whole map back.
//!
//! A map never guesses which sample is meant. A line that fits several
//! samples, or two lines that disagree about one, stops it, and what fits no
//! sample is reported.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use flowgo_table::{Cell, TableSink, XlsxFile};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::keywords::{MAX_EDITS, checked_name, checked_value, on_what, store};
use crate::plate::{well_of_name, well_position};
use crate::platemap_read::{Entry, Shape, Source, from_file, from_text, well_text};
use crate::sample::SampleRecord;
use crate::session::{Open, Session, StepReport};
use crate::tables::table_error;

/// The most columns one map can set.
const MAX_COLUMNS: usize = 60;
/// How many examples a message names.
const NAMED: usize = 5;
/// The columns of a list to fill in, when the samples hold nothing yet.
const USUAL: [&str; 3] = ["Cell line", "Stain", "Dose"];

/// A column to take from the map.
#[derive(Debug, Clone, Deserialize)]
pub struct ColumnChoice {
    /// Its name in the map, in any case.
    pub from: String,
    /// The keyword to set. The name in the map when it is left out.
    #[serde(default)]
    pub name: Option<String>,
}

/// The arguments of `platemap.read` and `platemap.apply`: either `text` or
/// `path`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlateMapArgs {
    /// The map, as pasted.
    #[serde(default)]
    pub text: Option<String>,
    /// An Excel workbook, or a .csv, .tsv or .txt file.
    #[serde(default)]
    pub path: Option<String>,
    /// The workbook's sheet. The first one with a map when it is left out.
    #[serde(default)]
    pub sheet: Option<String>,
    /// The samples the map is for. All of them when it is left out.
    #[serde(default)]
    pub samples: Option<Vec<u64>>,
    /// Whether a map that names no plate counts for every plate among the
    /// samples. Without it, a well that several samples have is a problem.
    #[serde(default)]
    pub every_plate: bool,
    /// The columns to take. All of them when it is left out.
    #[serde(default)]
    pub columns: Option<Vec<ColumnChoice>>,
}

/// A column of the map, as the preview shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapColumn {
    /// Its name in the map.
    pub from: String,
    /// The keyword it sets.
    pub name: String,
    /// Whether it is taken.
    pub used: bool,
    /// How many different values the matched samples get.
    pub values: usize,
}

/// A sample and what the map says it holds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapRow {
    /// The sample.
    pub sample: u64,
    /// Its file's name.
    pub name: String,
    /// Its well.
    pub well: Option<String>,
    /// Its plate, as the file names it.
    pub plate: Option<String>,
    /// A value for each column that is taken, in order. `None` where the map
    /// has none.
    pub values: Vec<Option<String>>,
}

/// How many keywords a map changes, counted once per sample and column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Changes {
    /// Values the samples did not have.
    pub set: usize,
    /// Values that take the place of another one set in the workspace.
    pub replaced: usize,
    /// Values set in the workspace that go away, because the map has the
    /// well but leaves the cell empty.
    pub cleared: usize,
    /// Values that are there already.
    pub same: usize,
}

/// What `platemap.read` found. Nothing is changed by it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlateMapPreview {
    /// The workbook's sheets.
    pub sheets: Vec<String>,
    /// The sheet that was read.
    pub sheet: Option<String>,
    /// Whether the map is a list or looks like the plate.
    pub shape: Shape,
    /// Its columns.
    pub columns: Vec<MapColumn>,
    /// The samples it says something about, in the workspace's order.
    pub rows: Vec<MapRow>,
    /// How many samples it was compared with.
    pub samples: usize,
    /// What would change.
    pub changes: Changes,
    /// What must be put right before the map can be used.
    pub problems: Vec<String>,
    /// What to know before using it.
    pub notes: Vec<String>,
}

/// What `platemap.apply` did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlateMapReport {
    /// The step of undo.
    #[serde(flatten)]
    pub step: StepReport,
    /// The keywords that were set.
    pub columns: Vec<String>,
    /// The samples the map says something about.
    pub matched: usize,
    /// What changed.
    pub changes: Changes,
    /// What to know about it.
    pub notes: Vec<String>,
}

/// The arguments of `platemap.write`.
#[derive(Debug, Clone, Deserialize)]
pub struct WriteList {
    /// The `.xlsx` file to write.
    pub path: String,
    /// The samples to list. All of them when it is left out.
    #[serde(default)]
    pub samples: Option<Vec<u64>>,
}

/// What `platemap.write` wrote.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListWritten {
    /// The file.
    pub path: String,
    /// The samples in it.
    pub rows: usize,
    /// The columns to fill in.
    pub columns: Vec<String>,
}

/// A sample as a map can name it.
struct Known<'a> {
    id: u64,
    record: &'a SampleRecord,
    well: Option<(u32, u32)>,
}

fn known(id: u64, record: &SampleRecord) -> Known<'_> {
    Known {
        id,
        record,
        well: record
            .well()
            .and_then(well_position)
            .or_else(|| well_of_name(&record.name).and_then(well_position)),
    }
}

/// Where a sample's plate is looked for, in this order: first what the
/// person named, last what the instrument wrote, which may be the same for
/// every plate.
#[derive(Clone, Copy, PartialEq)]
enum PlateBy {
    Keyword,
    Group,
    Folder,
    FileName,
}

impl PlateBy {
    const ALL: [PlateBy; 4] = [
        PlateBy::Group,
        PlateBy::FileName,
        PlateBy::Folder,
        PlateBy::Keyword,
    ];

    fn words(self) -> &'static str {
        match self {
            PlateBy::Keyword => "the files' plate keyword",
            PlateBy::Group => "the groups' names",
            PlateBy::Folder => "the files' folders",
            PlateBy::FileName => "the files' names",
        }
    }
}

fn folder(record: &SampleRecord) -> &str {
    // The path may have been written on another system.
    let above = record
        .path
        .rsplit_once(['/', '\\'])
        .map_or("", |(above, _)| above);
    above.rsplit(['/', '\\']).next().unwrap_or_default()
}

/// The number of a plate's name that is nothing but one: `1`, `P01`,
/// `Plate_001`.
fn plate_number(name: &str) -> Option<u64> {
    let name = name.trim().to_lowercase();
    let rest = name
        .strip_prefix("plate")
        .or_else(|| name.strip_prefix('p'))
        .unwrap_or(&name);
    let digits = rest.trim_start_matches(|c: char| c.is_whitespace() || "_-#.".contains(c));
    digits
        .chars()
        .all(|c| c.is_ascii_digit())
        .then(|| digits.parse().ok())
        .flatten()
}

/// Whether a text names a plate: it is its name, holds it as whole words,
/// or holds its number after "plate" or "p".
fn names_plate(text: &str, plate: &str) -> bool {
    let text = text.to_lowercase();
    let plate = plate.trim().to_lowercase();
    if text.trim() == plate {
        return true;
    }
    let ends = |at: usize| !text[at..].starts_with(char::is_alphanumeric);
    let starts = |at: usize| !text[..at].ends_with(char::is_alphanumeric);
    let Some(number) = plate_number(&plate) else {
        return !plate.is_empty()
            && text
                .match_indices(&plate)
                .any(|(at, found)| starts(at) && ends(at + found.len()));
    };
    if plate_number(&text) == Some(number) {
        return true;
    }
    ["plate", "p"].iter().any(|word| {
        text.match_indices(word).any(|(at, _)| {
            let rest =
                text[at + word.len()..].trim_start_matches(|c: char| c.is_whitespace() || "_-#.".contains(c));
            let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            starts(at)
                && !rest[digits..].starts_with(char::is_alphabetic)
                && rest[..digits].parse() == Ok(number)
        })
    })
}

fn bare_file(name: &str) -> String {
    let name = name.trim().to_lowercase();
    // A whole path names the file at its end.
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    name.strip_suffix(".fcs").unwrap_or(name).to_owned()
}

/// The samples, found by file and by well.
struct Index<'a> {
    samples: Vec<Known<'a>>,
    files: HashMap<String, Vec<usize>>,
    wells: HashMap<(u32, u32), Vec<usize>>,
    names: Names,
}

/// What the whole workspace says about names, also when a map is for some
/// of its samples only.
#[derive(Default)]
struct Names {
    /// The names of the groups each sample is in.
    groups: HashMap<u64, Vec<String>>,
    /// The file names that one sample has and no other.
    single: HashSet<String>,
    /// Whether the files' plate keyword tells plates apart. Some
    /// instruments write the same one on every plate, and then it would
    /// take one plate for another.
    keyword_tells: bool,
}

impl Names {
    fn of(open: &Open) -> Result<Names, AppError> {
        let mut names = Names {
            keyword_tells: true,
            ..Names::default()
        };
        for group in crate::groups::stored(open)?.values() {
            for id in group.members(&open.samples) {
                names.groups.entry(id).or_default().push(group.name.clone());
            }
        }
        let mut shared = HashSet::new();
        let mut places = HashSet::new();
        for (id, record) in &open.samples {
            let file = bare_file(&record.name);
            if !names.single.insert(file.clone()) {
                shared.insert(file);
            }
            if let (Some(plate), Some(well)) = (record.plate(), known(*id, record).well) {
                names.keyword_tells &= places.insert((plate.to_lowercase(), well));
            }
        }
        names.single.retain(|file| !shared.contains(file));
        Ok(names)
    }
}

impl<'a> Index<'a> {
    fn new(samples: Vec<Known<'a>>, names: Names) -> Index<'a> {
        let mut files: HashMap<String, Vec<usize>> = HashMap::new();
        let mut wells: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (at, sample) in samples.iter().enumerate() {
            files.entry(bare_file(&sample.record.name)).or_default().push(at);
            if let Some(well) = sample.well {
                wells.entry(well).or_default().push(at);
            }
        }
        Index {
            samples,
            files,
            wells,
            names,
        }
    }

    /// The samples of each plate the map names, looked for in one place.
    fn plates<'p>(&self, by: PlateBy, plates: &BTreeSet<&'p str>) -> HashMap<&'p str, HashSet<usize>> {
        plates
            .iter()
            .map(|plate| {
                let of = |sample: &Known<'_>| match by {
                    PlateBy::Keyword => {
                        self.names.keyword_tells
                            && sample.record.plate().is_some_and(|p| names_plate(p, plate))
                    }
                    PlateBy::Group => self
                        .names
                        .groups
                        .get(&sample.id)
                        .is_some_and(|names| names.iter().any(|name| names_plate(name, plate))),
                    PlateBy::Folder => names_plate(folder(sample.record), plate),
                    PlateBy::FileName => names_plate(&sample.record.name, plate),
                };
                let members = (0..self.samples.len())
                    .filter(|at| of(&self.samples[*at]))
                    .collect();
                (*plate, members)
            })
            .collect()
    }

    /// The plate an entry is narrowed by. A file name that only one sample
    /// has says enough by itself.
    fn plate_of<'e>(&self, entry: &'e Entry) -> Option<&'e str> {
        let alone = entry
            .file
            .as_ref()
            .is_some_and(|file| self.names.single.contains(&bare_file(file)));
        entry.plate.as_deref().filter(|_| !alone)
    }

    /// The samples an entry fits by its file and its well.
    fn fit(&self, entry: &Entry) -> Vec<usize> {
        let by_well = entry
            .well
            .map(|well| self.wells.get(&well).cloned().unwrap_or_default());
        match (&entry.file, by_well) {
            (Some(file), well) => {
                let named = self.files.get(&bare_file(file)).cloned().unwrap_or_default();
                match well {
                    Some(well) => named.into_iter().filter(|at| well.contains(at)).collect(),
                    None => named,
                }
            }
            (None, Some(well)) => well,
            (None, None) => Vec::new(),
        }
    }
}

/// `one, two and 3 more`.
fn some_of(names: &[String]) -> String {
    let shown = names.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(NAMED) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The samples each entry is for, with what stands in the way.
fn matched(
    index: &Index<'_>,
    entries: &[Entry],
    every_plate: bool,
    problems: &mut Vec<String>,
    notes: &mut Vec<String>,
) -> Vec<Vec<usize>> {
    let fits: Vec<Vec<usize>> = entries.iter().map(|entry| index.fit(entry)).collect();
    let plates: BTreeSet<&str> = entries.iter().filter_map(|e| index.plate_of(e)).collect();
    let mut found = fits.clone();
    if !plates.is_empty() {
        let narrowed = |members: &HashMap<&str, HashSet<usize>>| -> Vec<Vec<usize>> {
            entries
                .iter()
                .zip(&fits)
                .map(|(entry, fit)| match index.plate_of(entry) {
                    None => fit.clone(),
                    Some(plate) => fit
                        .iter()
                        .copied()
                        .filter(|at| members.get(plate).is_some_and(|m| m.contains(at)))
                        .collect(),
                })
                .collect()
        };
        // The place that gives the most lines one sample each.
        let mut best: Option<(usize, PlateBy, Vec<Vec<usize>>)> = None;
        for by in PlateBy::ALL {
            let result = narrowed(&index.plates(by, &plates));
            let ones = entries
                .iter()
                .zip(&result)
                .filter(|(entry, fit)| index.plate_of(entry).is_some() && fit.len() == 1)
                .count();
            if ones > best.as_ref().map_or(0, |(most, _, _)| *most) {
                best = Some((ones, by, result));
            }
        }
        match best {
            Some((_, by, result)) => {
                if by != PlateBy::Keyword {
                    notes.push(format!("The plates were told apart by {}.", by.words()));
                }
                found = result;
            }
            // A map of one plate, whose name the files do not carry.
            None if plates.len() == 1 && fits.iter().all(|fit| fit.len() <= 1) => {
                let plate = plates.first().copied().unwrap_or_default();
                notes.push(format!(
                    "No sample names the plate {plate}, so the samples were found by their wells alone."
                ));
            }
            None => {
                let names: Vec<String> = plates.iter().map(|p| (*p).to_owned()).collect();
                problems.push(format!(
                    "No sample could be told to be of plate {}. FlowGo looks at the files' plate keyword, groups, folders and file names. Put each plate's samples in a group with the plate's name, or save the list of samples and fill that in.",
                    some_of(&names)
                ));
                return vec![Vec::new(); entries.len()];
            }
        }
    }

    let mut several: Vec<(&Entry, usize)> = Vec::new();
    for (entry, fit) in entries.iter().zip(&found) {
        if fit.len() > 1 && !(every_plate && entry.plate.is_none() && entry.file.is_none()) {
            several.push((entry, fit.len()));
        }
    }
    if let Some((entry, count)) = several.first() {
        let what = match (&entry.file, entry.well) {
            (Some(file), _) => format!("The file name {file}"),
            (None, Some(well)) => format!("Well {}", well_text(well)),
            (None, None) => entry.at.clone(),
        };
        let plate = entry
            .plate
            .as_ref()
            .map(|p| format!(" of plate {p}"))
            .unwrap_or_default();
        let help = if entry.plate.is_some() || entry.file.is_some() {
            "Choose fewer samples."
        } else {
            "Choose the samples of one plate, add a Plate column to the map, or use the map for every plate."
        };
        problems.push(format!("{what}{plate} is {count} of the samples. {help}"));
    }
    found
}

/// A map compared with the workspace: the preview, and the samples as they
/// would be.
struct Plan {
    preview: PlateMapPreview,
    changed: Vec<(u64, SampleRecord)>,
}

fn source(arguments: &PlateMapArgs) -> Result<Source, AppError> {
    match (&arguments.text, &arguments.path) {
        (Some(text), None) => from_text(text),
        (None, Some(path)) => from_file(Path::new(path), arguments.sheet.as_deref()),
        _ => Err(AppError::invalid(
            "Give the plate map as text or as a path, one of them.",
        )),
    }
}

/// The samples meant by an optional list of ids.
fn scope<'a>(open: &'a Open, ids: Option<&[u64]>) -> Result<Vec<Known<'a>>, AppError> {
    let chosen: Vec<Known<'a>> = match ids {
        None => open
            .samples
            .iter()
            .map(|(id, record)| known(*id, record))
            .collect(),
        Some(ids) => {
            let ids: BTreeSet<u64> = ids.iter().copied().collect();
            ids.into_iter()
                .map(|id| {
                    open.samples
                        .get(&id)
                        .map(|record| known(id, record))
                        .ok_or_else(|| AppError::not_found(format!("The workspace has no sample {id}.")))
                })
                .collect::<Result<_, _>>()?
        }
    };
    if chosen.is_empty() {
        return Err(AppError::invalid("There are no samples here for a plate map."));
    }
    Ok(chosen)
}

/// The columns to take, with the keyword each one sets.
fn columns_of(
    names: &[String],
    choice: Option<&[ColumnChoice]>,
    problems: &mut Vec<String>,
) -> Result<Vec<MapColumn>, AppError> {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    if let Some(unknown) = choice
        .unwrap_or_default()
        .iter()
        .find(|c| !names.iter().any(|name| same(name, &c.from)))
    {
        return Err(AppError::invalid(format!(
            "The plate map has no column {}. Its columns are {}.",
            unknown.from,
            names.join(", ")
        )));
    }
    let mut columns: Vec<MapColumn> = Vec::new();
    for from in names {
        let chosen = choice.map(|list| list.iter().find(|c| same(&c.from, from)));
        let used = chosen.is_none_or(|found| found.is_some());
        let name = chosen
            .flatten()
            .and_then(|c| c.name.as_deref())
            .map_or(from.as_str(), str::trim)
            .to_owned();
        if used {
            if let Err(error) = checked_name(&name) {
                problems.push(format!("Column {from}: {}", error.message));
            }
            if columns.iter().any(|c| c.used && same(&c.name, &name)) {
                problems.push(format!("Two columns would set {name}. Give one another name."));
            }
        }
        columns.push(MapColumn {
            from: from.clone(),
            name,
            used,
            values: 0,
        });
    }
    match columns.iter().filter(|c| c.used).count() {
        0 => problems.push("No column of the plate map is chosen.".to_owned()),
        1..=MAX_COLUMNS => {}
        count => problems.push(format!(
            "The plate map has {count} columns; at most {MAX_COLUMNS} can be set at once."
        )),
    }
    Ok(columns)
}

fn plan(open: &Open, source: Source, arguments: &PlateMapArgs) -> Result<Plan, AppError> {
    let samples = scope(open, arguments.samples.as_deref())?;
    let count = samples.len();
    let index = Index::new(samples, Names::of(open)?);
    let map = source.map;
    let mut problems = Vec::new();
    let mut notes = Vec::new();
    let mut columns = columns_of(&map.columns, arguments.columns.as_deref(), &mut problems)?;
    let found = matched(
        &index,
        &map.entries,
        arguments.every_plate,
        &mut problems,
        &mut notes,
    );
    if !map.problems.is_empty() {
        notes.push(match map.problems.as_slice() {
            [one] => one.clone(),
            many => format!(
                "{} lines or columns were left out: {}",
                many.len(),
                many.iter().take(NAMED).cloned().collect::<Vec<_>>().join(" ")
            ),
        });
    }

    // What the map says about each sample, column by column. Several lines
    // may speak of one sample, as a cell line for a row of wells and a stain
    // for a column of them; an empty cell gives way to a value.
    let mut said: BTreeMap<usize, BTreeMap<usize, String>> = BTreeMap::new();
    let mut disagree: Vec<String> = Vec::new();
    let mut nowhere: Vec<String> = Vec::new();
    for (entry, fit) in map.entries.iter().zip(&found) {
        if fit.is_empty() && entry.values.iter().any(|(_, value)| !value.is_empty()) {
            let name = match (entry.well, &entry.file, &entry.plate) {
                (_, Some(file), _) => file.clone(),
                (Some(well), None, Some(plate)) => format!("{} of plate {plate}", well_text(well)),
                (Some(well), None, None) => well_text(well),
                (None, None, _) => entry.at.clone(),
            };
            if !nowhere.contains(&name) {
                nowhere.push(name);
            }
        }
        for at in fit {
            let values = said.entry(*at).or_default();
            for (column, value) in entry.values.iter().filter(|(c, _)| columns[*c].used) {
                let known = values.entry(*column).or_default();
                if known.is_empty() {
                    known.clone_from(value);
                } else if !value.is_empty() && known != value {
                    disagree.push(format!(
                        "{} of {} is both {known} and {value}",
                        columns[*column].name, index.samples[*at].record.name
                    ));
                }
            }
        }
    }
    if let Some(first) = disagree.first() {
        problems.push(match disagree.len() {
            1 => format!("{first}."),
            more => format!(
                "{first}, and {} like it.",
                plural(more - 1, "more value is", "more values are")
            ),
        });
    }
    if said.is_empty() && problems.is_empty() {
        problems.push(
            "No line of the plate map fits a sample. The samples are found by their wells or file names."
                .to_owned(),
        );
    } else if !nowhere.is_empty() && !said.is_empty() {
        notes.push(format!(
            "{} no sample here: {}.",
            if nowhere.len() == 1 {
                "1 well or file of the map has".to_owned()
            } else {
                format!("{} wells or files of the map have", nowhere.len())
            },
            some_of(&nowhere)
        ));
    }
    let left: Vec<String> = (0..index.samples.len())
        .filter(|at| !said.contains_key(at))
        .map(|at| index.samples[at].record.name.clone())
        .collect();
    if !left.is_empty() && !said.is_empty() {
        notes.push(format!(
            "The map says nothing about {}: {}.",
            plural(left.len(), "sample", "samples"),
            some_of(&left)
        ));
    }

    let mut changes = Changes::default();
    let mut changed = Vec::new();
    let mut rows = Vec::new();
    let mut different: Vec<BTreeSet<&str>> = vec![BTreeSet::new(); columns.len()];
    for (at, values) in &said {
        let sample = &index.samples[*at];
        let mut record = sample.record.clone();
        let mut touched = false;
        for (column, value) in values {
            let name = &columns[*column].name;
            let had = record
                .edit_of(name)
                .map(|(key, value)| (key.to_owned(), value.to_owned()));
            if value.is_empty() {
                if had.is_none() {
                    continue;
                }
                changes.cleared += 1;
            } else {
                different[*column].insert(value);
                if let Err(error) = checked_value(value) {
                    problems.push(format!("{name} of {}: {}", record.name, error.message));
                    continue;
                }
                match &had {
                    None => changes.set += 1,
                    Some((_, old)) if old != value => changes.replaced += 1,
                    Some((key, _)) => {
                        changes.same += 1;
                        if key == name {
                            continue;
                        }
                    }
                }
            }
            touched = true;
            record.edited.retain(|key, _| !key.eq_ignore_ascii_case(name));
            if !value.is_empty() {
                record.edited.insert(name.clone(), value.clone());
            }
        }
        if record.edited.len() > MAX_EDITS {
            problems.push(format!(
                "{} would have more than {MAX_EDITS} edited keywords.",
                record.name
            ));
        }
        rows.push(MapRow {
            sample: sample.id,
            name: record.name.clone(),
            well: sample.well.map(well_text),
            plate: sample.record.plate().map(str::to_owned),
            values: (0..columns.len())
                .filter(|column| columns[*column].used)
                .map(|column| values.get(&column).filter(|value| !value.is_empty()).cloned())
                .collect(),
        });
        if touched {
            changed.push((sample.id, record));
        }
    }
    for (column, values) in columns.iter_mut().zip(&different) {
        column.values = values.len();
    }
    if changes.cleared > 0 {
        notes.push(format!(
            "{} set before will be taken away, because the map leaves those cells empty.",
            plural(changes.cleared, "value", "values")
        ));
    }
    Ok(Plan {
        preview: PlateMapPreview {
            sheets: source.sheets,
            sheet: source.sheet,
            shape: map.shape,
            columns,
            rows,
            samples: count,
            changes,
            problems,
            notes,
        },
        changed,
    })
}

/// Every name the samples' labels have, once whatever its case, in order.
pub(crate) fn label_names<'a>(labels: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for name in labels {
        names.entry(name.to_lowercase()).or_insert_with(|| name.clone());
    }
    names.into_values().collect()
}

impl Session {
    /// Reads a plate map and compares it with the samples, without changing
    /// anything.
    pub fn read_plate_map(&self, arguments: &PlateMapArgs) -> Result<PlateMapPreview, AppError> {
        let source = source(arguments)?;
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(plan(open, source, arguments)?.preview)
    }

    /// Reads a plate map and sets what it says on the samples, as one step
    /// of undo. A map with a problem changes nothing.
    pub fn apply_plate_map(&self, arguments: &PlateMapArgs) -> Result<PlateMapReport, AppError> {
        let source = source(arguments)?;
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let Plan { preview, changed } = plan(open, source, arguments)?;
        if !preview.problems.is_empty() {
            return Err(AppError::invalid(preview.problems.join(" ")));
        }
        let columns: Vec<String> = preview
            .columns
            .iter()
            .filter(|c| c.used)
            .map(|c| c.name.clone())
            .collect();
        let label = format!("Plate map: {} on {}", some_of(&columns), on_what(&changed));
        Ok(PlateMapReport {
            step: store(open, "platemap.apply", &label, changed)?,
            columns,
            matched: preview.rows.len(),
            changes: preview.changes,
            notes: preview.notes,
        })
    }

    /// Writes the samples as a list to fill in: file name, plate and well,
    /// then what the samples hold, or empty columns for the usual three.
    pub fn write_plate_list(&self, arguments: &WriteList) -> Result<ListWritten, AppError> {
        let mut path = PathBuf::from(&arguments.path);
        match path.extension().map(|e| e.to_string_lossy().to_lowercase()) {
            None => {
                path.set_extension("xlsx");
            }
            Some(extension) if extension == "xlsx" => {}
            Some(_) => return Err(AppError::invalid("The list of samples is an .xlsx file.")),
        }
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let samples = scope(open, arguments.samples.as_deref())?;
        // Instruments give every plate the same name, and files the same
        // names on every plate. Then the folder tells them apart.
        let apart = |plate: fn(&SampleRecord) -> &str| {
            let mut seen = HashSet::new();
            open.samples
                .values()
                .all(|record| seen.insert((bare_file(&record.name), plate(record).to_lowercase())))
        };
        let keyword: fn(&SampleRecord) -> &str = |record| record.plate().unwrap_or_default();
        let plate = if !apart(keyword) && apart(folder) {
            folder
        } else {
            keyword
        };

        let labels: Vec<BTreeMap<String, String>> = samples.iter().map(|s| s.record.labels()).collect();
        let mut columns = label_names(labels.iter().flat_map(BTreeMap::keys));
        if columns.is_empty() {
            columns = USUAL.map(str::to_owned).to_vec();
        }
        let text = |text: &str| Cell::Text(text.to_owned());
        let mut file = XlsxFile::create(&path).map_err(table_error)?;
        let widths: Vec<f64> = [44.0, 16.0, 8.0]
            .into_iter()
            .chain(columns.iter().map(|_| 18.0))
            .collect();
        file.set_widths(&widths).map_err(table_error)?;
        let head: Vec<Cell> = ["File name", "Plate", "Well"]
            .into_iter()
            .chain(columns.iter().map(String::as_str))
            .map(text)
            .collect();
        file.write_row(&head).map_err(table_error)?;
        for (sample, labels) in samples.iter().zip(&labels) {
            let mut row = vec![
                text(&sample.record.name),
                text(plate(sample.record)),
                text(&sample.well.map(well_text).unwrap_or_default()),
            ];
            row.extend(columns.iter().map(|name| {
                let value = labels
                    .iter()
                    .find(|(key, _)| key.to_lowercase() == name.to_lowercase());
                value.map_or(Cell::Empty, |(_, value)| text(value))
            }));
            file.write_row(&row).map_err(table_error)?;
        }
        file.finish().map_err(table_error)?;
        Ok(ListWritten {
            path: path.to_string_lossy().into_owned(),
            rows: samples.len(),
            columns,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plates_are_found_under_the_names_people_give_them() {
        for (text, plate) in [
            ("Plate_001", "1"),
            ("plate_001", "Plate 1"),
            ("P01_A01-Sample.fcs", "1"),
            ("run 3 plate-2 day 1", "2"),
            ("Day 2 rep B", "rep b"),
            ("7", "P07"),
        ] {
            assert!(names_plate(text, plate), "{text} is {plate}");
        }
        for (text, plate) in [
            ("Plate_010", "1"),
            ("A01-Sample_001.fcs", "1"),
            ("P1b", "1"),
            ("top 1", "1"),
            ("Day 2 rep B2", "rep B"),
            ("", "1"),
        ] {
            assert!(!names_plate(text, plate), "{text} is not {plate}");
        }
    }

    #[test]
    fn messages_name_a_few() {
        let names: Vec<String> = (1..=7).map(|n| format!("A{n}")).collect();
        assert_eq!(some_of(&names), "A1, A2, A3, A4, A5 and 2 more");
        assert_eq!(some_of(&names[..2]), "A1, A2");
    }
}
