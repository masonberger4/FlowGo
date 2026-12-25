//! Unmixing a plate in one step, and the control map that makes the next
//! plate the same step again.
//!
//! A control map says which wells of a plate hold the controls and what
//! each is for. It is kept by name beside FlowGo's other settings
//! (`control-maps.json`), not in a workspace, because the next plate is
//! usually in another one.
//!
//! * `comp.propose` answers, for the samples of a plate, which of them
//!   FlowGo would take as controls and why: from a control map by well, or
//!   else from what the plate map says of the wells
//!   ([`crate::map_controls`]), or else from the samples' names. When asked
//!   to, it looks at the cells instead ([`flowgo_comp::suggest`]), for plates whose names say
//!   nothing. It stores nothing.
//! * `comp.unmix` does the whole step: it takes the controls given, those
//!   of a control map, or else FlowGo's own proposal, builds the matrix
//!   ([`Session::comp_run`]), and stores it and gives it to the plate's
//!   samples as one step of undo ([`Session::comp_apply`]), with the
//!   quality figures kept beside the matrix. It can keep the controls as a
//!   control map for the next plate.
//!
//! Which wells are controls is the person's to say; FlowGo proposes and
//! judges. Several wells may carry one stain: the engine pools the good
//! ones that agree and says which it left out
//! ([`flowgo_comp::quality`]).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use flowgo_comp::auto::{self, Channels};
use flowgo_comp::autofluor::UnstainedEvents;
use flowgo_comp::suggest::{self, Coloured, Doubt};
use flowgo_fcs::FcsFile;
use serde::{Deserialize, Serialize};

use crate::comp::{
    ApplyArgs, ChannelArgs, CompReport, ControlSpec, ControlUse, Method, Preview, RunArgs, Setup, comp_error,
};
use crate::error::AppError;
use crate::map_controls::{self, AskedStain};
use crate::session::Session;

/// The most control maps that are kept.
const MAPS_LIMIT: usize = 200;

/// The most controls of one stain, and the most unstained ones, that are
/// proposed from the cells. More add time and no better signature, and the
/// person has to look at each.
const STAIN_LIMIT: usize = 12;
const PLAIN_LIMIT: usize = 24;

/// One well of a control map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapEntry {
    /// The well, such as "A01".
    pub well: String,
    /// What the control in it is for.
    #[serde(rename = "use")]
    pub usage: ControlUse,
    /// The name of its stain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stain: Option<String>,
    /// The detector that measures its stain, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detector: Option<String>,
}

/// Which wells of a plate hold the controls, kept by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlMap {
    /// The map's name.
    pub name: String,
    /// The control wells.
    pub entries: Vec<MapEntry>,
}

/// The arguments of `comp.map_remove`.
#[derive(Debug, Clone, Deserialize)]
pub struct MapName {
    /// The map's name.
    pub name: String,
}

/// Where a proposal without a control map comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposeBy {
    /// What the samples' names say.
    Names,
    /// What the plate map says of the wells.
    PlateMap,
}

/// The arguments of `comp.propose`.
#[derive(Debug, Clone, Deserialize)]
pub struct ProposeArgs {
    /// The samples of the plate.
    pub samples: Vec<u64>,
    /// The control map to go by.
    #[serde(default)]
    pub map: Option<String>,
    /// What to go by without a control map. When it is left out, the plate
    /// map when it says what the wells were stained with, else the names.
    #[serde(default)]
    pub by: Option<ProposeBy>,
    /// What texts of the plate map's stain columns mean, as the person said:
    /// "unstained", "not a control", or the name of the one stain.
    #[serde(default)]
    pub stains: BTreeMap<String, String>,
    /// Look at the cells of the samples instead of at names or a map. Reads
    /// a part of every file and takes some seconds.
    #[serde(default)]
    pub cells: bool,
    /// With `cells`: other samples among which controls may be, such as
    /// those of another plate of the same experiment.
    #[serde(default)]
    pub beside: Vec<u64>,
}

/// One control FlowGo would take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Proposed {
    /// The control, in the form `comp.run` takes.
    #[serde(flatten)]
    pub control: ControlSpec,
    /// The sample's name.
    pub name: String,
    /// Its well.
    pub well: Option<String>,
    /// Why FlowGo would take it, as a sentence.
    pub why: String,
    /// What the plate map says of it, when that is why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
    /// Whether it is not among the samples asked about.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
}

/// The reply of `comp.propose`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Proposal {
    /// Where the proposal comes from: "map", "plate_map", "names", "cells"
    /// or "none".
    pub source: &'static str,
    /// The control map that was used.
    pub map: Option<String>,
    /// The controls, in the samples' order.
    pub controls: Vec<Proposed>,
    /// What the plate map says that FlowGo cannot read, for the person to
    /// answer in `stains`.
    pub asked: Vec<AskedStain>,
    /// What the person should know, as sentences.
    pub notes: Vec<String>,
    /// The names of the control maps that are kept.
    pub maps: Vec<String>,
}

/// The arguments of `comp.unmix`.
#[derive(Debug, Clone, Deserialize)]
pub struct UnmixArgs {
    /// The samples that get the matrix: the plate.
    pub samples: Vec<u64>,
    /// The controls and their uses. They may be on another plate.
    #[serde(default)]
    pub controls: Vec<ControlSpec>,
    /// A control map, whose wells are looked up among `samples` and added
    /// to `controls`.
    #[serde(default)]
    pub map: Option<String>,
    /// Add the controls that `comp.propose` gives by this.
    #[serde(default)]
    pub by: Option<ProposeBy>,
    /// What texts of the plate map mean, as for `comp.propose`.
    #[serde(default)]
    pub stains: BTreeMap<String, String>,
    /// Samples not to take as controls, whatever a map or a proposal says.
    #[serde(default)]
    pub leave_out: Vec<u64>,
    /// Keep the controls that are among `samples` as a control map of this
    /// name, for the next plate.
    #[serde(default)]
    pub save_map: Option<String>,
    /// The kind of matrix. Without one, the kind that suits the instrument.
    #[serde(default)]
    pub method: Option<Method>,
    /// Whether to take autofluorescence out. Without a value: yes when
    /// unmixing spectrally.
    #[serde(default)]
    pub autofluorescence: Option<bool>,
    /// The matrix's name.
    #[serde(default)]
    pub name: Option<String>,
    /// Stop before anything is stored when gates of the samples would lose
    /// a parameter they are on. The report then says which, in `held`, and
    /// the preview has the matrix, for `comp.apply`.
    #[serde(default)]
    pub hold: bool,
}

/// The reply of `comp.unmix`.
#[derive(Debug, Clone, Serialize)]
pub struct UnmixReply {
    /// The controls that were used, with where each came from.
    pub controls: Vec<Proposed>,
    /// What the engine made of them, with the quality figures.
    pub preview: Preview,
    /// What was stored and which samples got the matrix.
    pub report: CompReport,
    /// The control map that was kept, when one was asked for.
    pub saved_map: Option<String>,
    /// What the person should know about the proposal and the map, as
    /// sentences. The matrix's own notes are in the preview.
    pub notes: Vec<String>,
}

fn clean(text: &str) -> String {
    text.trim().to_owned()
}

/// A well's name in one spelling: upper case, without a zero before a
/// single digit, so that "a1" and "A01" are the same well.
fn well_key(well: &str) -> String {
    let well = well.trim().to_uppercase();
    let letters: String = well.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let digits = well[letters.len()..].trim_start_matches('0');
    if !letters.is_empty() && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        format!("{letters}{digits}")
    } else {
        well
    }
}

/// A name without anything but its letters and digits, in lower case.
fn bare(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The stain names of `known` that `text` holds as a word of its own, or
/// as two words in a row ("PE Cy7"). A name inside a longer word does not
/// count, and of two names where one holds the other ("PE" in "PE-Cy7")
/// only the longer is kept.
fn stains_named<'a>(text: &str, known: &'a [String]) -> Vec<&'a str> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let mut runs: Vec<String> = words.clone();
    runs.extend(words.windows(2).map(|pair| pair.concat()));
    let mut found: Vec<&str> = known
        .iter()
        .filter(|stain| {
            let key = bare(stain);
            key.len() >= 2 && runs.contains(&key)
        })
        .map(String::as_str)
        .collect();
    let all = found.clone();
    found.retain(|stain| {
        let key = bare(stain);
        !all.iter().any(|other| {
            let longer = bare(other);
            longer.len() > key.len() && longer.contains(&key)
        })
    });
    found.dedup_by_key(|stain| bare(stain));
    found
}

/// One sample of the plate, copied out of the workspace.
pub(crate) struct Member {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) well: Option<String>,
    plate: Option<String>,
    /// The name and the keywords that may say what the sample is.
    texts: Vec<String>,
    pub(crate) path: String,
    /// What the workspace says it holds, such as a plate map's columns.
    pub(crate) labels: BTreeMap<String, String>,
}

/// The row and the column a sample stands in, each with its plate, so that
/// neighbours have a name in common. Empty without a well.
///
/// Some instruments give every plate the same name, so a plate is told by
/// the folder too, and by what stands before the well in the file's name.
fn lines_of(member: &Member) -> Vec<String> {
    let well = member.well.as_deref().map(well_key).unwrap_or_default();
    let split = well.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
    if split == 0 {
        return Vec::new();
    }
    let (row, column) = well.split_at(split);
    let folder = Path::new(&member.path)
        .parent()
        .unwrap_or(Path::new(""))
        .display();
    let name = member.name.to_ascii_uppercase();
    let before = [member.well.as_deref().unwrap_or_default().trim(), &well]
        .iter()
        .find_map(|well| name.find(&well.to_ascii_uppercase()))
        .map_or("", |at| &name[..at]);
    let plate = format!(
        "{folder} {} {before}",
        member.plate.as_deref().unwrap_or_default()
    );
    vec![format!("{plate} row {row}"), format!("{plate} column {column}")]
}

/// The cells of every sample, read on all processors. `None` for a sample
/// that cannot be read or lacks one of `detectors`.
fn read_cells(members: &[Member], detectors: &[String]) -> Vec<Option<UnstainedEvents>> {
    let read = |member: &Member| {
        let file = FcsFile::open(&member.path).ok()?;
        auto::cells_of(&file, detectors).ok()
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let part = members.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = members
            .chunks(part)
            .map(|part| scope.spawn(move || part.iter().map(read).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    })
}

impl Session {
    fn maps_file(&self) -> PathBuf {
        self.config.data_dir.join("control-maps.json")
    }

    /// The control maps that are kept, in the order they were saved.
    pub fn comp_maps(&self) -> Vec<ControlMap> {
        fs::read(self.maps_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_maps(&self, maps: &[ControlMap]) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(maps)?;
        let target = self.maps_file();
        let temp = target.with_extension("json.tmp");
        let failed =
            |e: std::io::Error| AppError::internal(format!("The control maps could not be saved: {e}."));
        fs::create_dir_all(&self.config.data_dir).map_err(failed)?;
        // Written under another name and renamed, so a crash in the middle
        // leaves the old list.
        fs::write(&temp, bytes).map_err(failed)?;
        fs::rename(&temp, &target).map_err(failed)
    }

    /// Keeps a control map. One of the same name, compared without regard
    /// to case, is replaced.
    pub fn comp_map_save(&self, map: ControlMap) -> Result<Vec<ControlMap>, AppError> {
        let name = clean(&map.name);
        if name.is_empty() {
            return Err(AppError::invalid("Give the control map a name."));
        }
        let mut entries: Vec<MapEntry> = Vec::new();
        for entry in map.entries {
            let key = well_key(&entry.well);
            if key.is_empty() {
                return Err(AppError::invalid("Every control of a map needs its well."));
            }
            if entries.iter().any(|known| well_key(&known.well) == key) {
                return Err(AppError::invalid(format!(
                    "Two controls are from well {}. A control map is for one plate at a time.",
                    entry.well.trim()
                )));
            }
            entries.push(MapEntry {
                well: clean(&entry.well).to_uppercase(),
                usage: entry.usage,
                stain: entry.stain.map(|s| clean(&s)).filter(|s| !s.is_empty()),
                detector: entry.detector.map(|s| clean(&s)).filter(|s| !s.is_empty()),
            });
        }
        if entries.is_empty() {
            return Err(AppError::invalid("A control map needs at least one well."));
        }
        let mut maps = self.comp_maps();
        maps.retain(|known| !known.name.eq_ignore_ascii_case(&name));
        if maps.len() >= MAPS_LIMIT {
            return Err(AppError::invalid(format!(
                "There are {MAPS_LIMIT} control maps already. Remove one first."
            )));
        }
        maps.push(ControlMap { name, entries });
        self.write_maps(&maps)?;
        Ok(maps)
    }

    /// Removes a control map by name.
    pub fn comp_map_remove(&self, arguments: &MapName) -> Result<Vec<ControlMap>, AppError> {
        let mut maps = self.comp_maps();
        let before = maps.len();
        maps.retain(|known| !known.name.eq_ignore_ascii_case(arguments.name.trim()));
        if maps.len() == before {
            return Err(AppError::not_found(format!(
                "There is no control map named {}.",
                arguments.name.trim()
            )));
        }
        self.write_maps(&maps)?;
        Ok(maps)
    }

    fn map_named(&self, name: &str) -> Result<ControlMap, AppError> {
        self.comp_maps()
            .into_iter()
            .find(|map| map.name.eq_ignore_ascii_case(name.trim()))
            .ok_or_else(|| AppError::not_found(format!("There is no control map named {}.", name.trim())))
    }

    pub(crate) fn sample_ids(&self) -> Result<Vec<u64>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(open.samples.keys().copied().collect())
    }

    pub(crate) fn members(&self, samples: &[u64]) -> Result<Vec<Member>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        samples
            .iter()
            .map(|id| {
                let record = open
                    .samples
                    .get(id)
                    .ok_or_else(|| AppError::not_found(format!("The workspace has no sample {id}.")))?;
                let mut texts = vec![record.name.clone()];
                texts.extend(
                    ["TUBE NAME", "$SRC", "$SMNO"]
                        .iter()
                        .filter_map(|key| record.value(key))
                        .map(str::to_owned),
                );
                Ok(Member {
                    id: *id,
                    name: record.name.clone(),
                    well: record.well().map(str::to_owned).filter(|well| !well.is_empty()),
                    plate: record.plate().map(str::to_owned),
                    texts,
                    path: record.path.clone(),
                    labels: record.labels(),
                })
            })
            .collect()
    }

    /// Which of `samples` FlowGo would take as controls, and why. Reads no
    /// events unless asked to look at the cells, and stores nothing.
    pub fn comp_propose(&self, arguments: &ProposeArgs) -> Result<Proposal, AppError> {
        if arguments.cells {
            return self.propose_from_cells(arguments);
        }
        let members = self.members(&arguments.samples)?;
        let maps: Vec<String> = self.comp_maps().into_iter().map(|map| map.name).collect();
        let mut notes = Vec::new();
        if let Some(name) = arguments.map.as_deref().filter(|name| !name.trim().is_empty()) {
            let map = self.map_named(name)?;
            let mut controls = Vec::new();
            let mut missing = Vec::new();
            for entry in &map.entries {
                let key = well_key(&entry.well);
                let mut found = members
                    .iter()
                    .filter(|member| member.well.as_deref().is_some_and(|well| well_key(well) == key));
                match (found.next(), found.next()) {
                    (Some(member), None) => controls.push(Proposed {
                        control: ControlSpec {
                            sample: member.id,
                            usage: entry.usage,
                            stain: entry.stain.clone(),
                            detector: entry.detector.clone(),
                        },
                        name: member.name.clone(),
                        well: member.well.clone(),
                        why: format!("Well {} in the control map {}.", entry.well, map.name),
                        says: None,
                        elsewhere: false,
                    }),
                    (Some(_), Some(_)) => {
                        return Err(AppError::invalid(format!(
                            "More than one of these samples is from well {}. A control map is for one plate at a time.",
                            entry.well
                        )));
                    }
                    _ => missing.push(entry.well.clone()),
                }
            }
            if !missing.is_empty() {
                notes.push(format!(
                    "The control map {} names {} that these samples do not have: {}.",
                    map.name,
                    if missing.len() == 1 { "a well" } else { "wells" },
                    missing.join(", ")
                ));
            }
            return Ok(Proposal {
                source: "map",
                map: Some(map.name),
                controls,
                asked: Vec::new(),
                notes,
                maps,
            });
        }

        let by_plate_map = match arguments.by {
            Some(by) => by == ProposeBy::PlateMap,
            None => map_controls::names_stains(&members),
        };
        if by_plate_map && map_controls::names_stains(&members) {
            return self.propose_from_plate_map(&arguments.samples, &arguments.stains, maps);
        }
        if by_plate_map {
            return Ok(Proposal {
                source: "none",
                map: None,
                controls: Vec::new(),
                asked: Vec::new(),
                notes: vec![map_controls::no_stain_column(&members).unwrap_or_else(|| {
                    "These samples have no plate map. Paste or import one that says what the wells were stained with, or take the controls from elsewhere."
                        .to_owned()
                })],
                maps,
            });
        }

        // From the names. The stain names an instrument wrote for its
        // detectors are the ones looked for.
        let stains: Vec<String> = members
            .iter()
            .find_map(|member| FcsFile::open(&member.path).ok())
            .map(|file| {
                Channels::of(&file)
                    .detectors_of(&file)
                    .into_iter()
                    .filter_map(|detector| detector.fluorochrome)
                    .collect()
            })
            .unwrap_or_default();
        let mut controls = Vec::new();
        for member in &members {
            if member.texts.iter().any(|text| auto::named_unstained(text)) {
                controls.push(Proposed {
                    control: ControlSpec {
                        sample: member.id,
                        usage: ControlUse::Unstained,
                        stain: None,
                        detector: None,
                    },
                    name: member.name.clone(),
                    well: member.well.clone(),
                    why: "Its name says it is unstained.".to_owned(),
                    says: None,
                    elsewhere: false,
                });
                continue;
            }
            let mut named: Vec<&str> = member
                .texts
                .iter()
                .flat_map(|text| stains_named(text, &stains))
                .collect();
            named.sort_unstable();
            named.dedup();
            // A name with two stains is a stained sample, not a control of
            // either.
            if let [stain] = named.as_slice() {
                controls.push(Proposed {
                    control: ControlSpec {
                        sample: member.id,
                        usage: ControlUse::Stain,
                        stain: Some((*stain).to_owned()),
                        detector: None,
                    },
                    name: member.name.clone(),
                    well: member.well.clone(),
                    why: format!("Its name holds the stain {stain} and no other."),
                    says: None,
                    elsewhere: false,
                });
            }
        }
        if controls.is_empty() {
            notes.extend(map_controls::no_stain_column(&members));
            notes.push(
                "The samples' names do not say which are controls. Pick the control wells and say what each is for, or let FlowGo look for them in the cells; they can then be kept as a control map for the next plate."
                    .to_owned(),
            );
        } else if !controls.iter().any(|c| c.control.usage == ControlUse::Stain) {
            notes.push(
                "No sample's name holds a stain, so only unstained controls are proposed. Add the wells that carry each stain."
                    .to_owned(),
            );
        }
        Ok(Proposal {
            source: if controls.is_empty() { "none" } else { "names" },
            map: None,
            controls,
            asked: Vec::new(),
            notes,
            maps,
        })
    }

    /// The controls as the cells of the samples show them.
    fn propose_from_cells(&self, arguments: &ProposeArgs) -> Result<Proposal, AppError> {
        let mut ids = arguments.samples.clone();
        ids.extend(
            arguments
                .beside
                .iter()
                .filter(|id| !arguments.samples.contains(id)),
        );
        let members = self.members(&ids)?;
        let maps: Vec<String> = self.comp_maps().into_iter().map(|map| map.name).collect();
        let (names, detectors): (Vec<String>, Vec<String>) = members
            .iter()
            .find_map(|member| FcsFile::open(&member.path).ok())
            .map(|file| Channels::of(&file).detectors_of(&file))
            .unwrap_or_default()
            .into_iter()
            .map(|detector| {
                let label = detector
                    .fluorochrome
                    .unwrap_or_else(|| detector.name.trim_end_matches("-A").to_owned());
                (detector.name, label)
            })
            .unzip();
        let read = read_cells(&members, &names);
        let (looked, cells): (Vec<&Member>, Vec<UnstainedEvents>) = members
            .iter()
            .zip(read)
            .filter_map(|(member, cells)| Some((member, cells?)))
            .unzip();
        let lines: Vec<Vec<String>> = looked.iter().map(|member| lines_of(member)).collect();
        let found = suggest::suggest(&cells, &lines).map_err(|e| comp_error(&e))?;

        let mut controls = Vec::new();
        let mut notes = Vec::new();
        let mut propose = |at: usize, usage: ControlUse, stain: Option<String>, why: String| {
            controls.push(Proposed {
                control: ControlSpec {
                    sample: looked[at].id,
                    usage,
                    stain,
                    detector: None,
                },
                name: looked[at].name.clone(),
                well: looked[at].well.clone(),
                why,
                says: None,
                elsewhere: false,
            });
        };
        let step = found.plain.len().div_ceil(PLAIN_LIMIT).max(1);
        for at in found.plain.iter().step_by(step) {
            propose(
                *at,
                ControlUse::Unstained,
                None,
                "Its cells show none of the colors that other samples have.".to_owned(),
            );
        }
        let stains: Vec<&str> = found
            .colours
            .iter()
            .map(|colour| detectors[colour.detector].as_str())
            .collect();
        for (place, colour) in found.colours.iter().enumerate() {
            let mut best: Vec<&Coloured> = colour.controls();
            let fit = best.len();
            best.sort_by(|a, b| b.light.total_cmp(&a.light));
            best.truncate(STAIN_LIMIT);
            best.sort_by_key(|one| one.sample);
            // Two colours can be brightest in one detector.
            let twin = stains[..place]
                .iter()
                .filter(|name| **name == stains[place])
                .count();
            let stain = if twin == 0 {
                stains[place].to_owned()
            } else {
                format!("{} ({})", stains[place], twin + 1)
            };
            for one in &best {
                let mut why = format!(
                    "{}% of its cells show light that is brightest in {}.",
                    (one.share * 100.0).round(),
                    names[colour.detector]
                );
                if !one.also.is_empty() {
                    let also: Vec<&str> = one.also.iter().map(|other| stains[*other]).collect();
                    why.push_str(&format!(
                        " It also shows the light of {}, so it is unsure as a control.",
                        also.join(" and ")
                    ));
                }
                propose(one.sample, ControlUse::Stain, Some(stain.clone()), why);
            }
            notes.push(format!(
                "{} of {} samples show light that is brightest in {}{}. FlowGo cannot know the stain, so it is named after the detector.",
                colour.samples.len(),
                looked.len(),
                names[colour.detector],
                if fit > best.len() {
                    format!("; the {} in which it is strongest are proposed", best.len())
                } else {
                    String::new()
                },
            ));
        }
        if !found.plain.is_empty() {
            notes.push(
                "The samples proposed as unstained lack a color that others have. A dye that went into every well, such as a live/dead dye, cannot be seen this way, so check that they are unstained."
                    .to_owned(),
            );
        }
        let simple: Vec<&str> = found
            .simple
            .iter()
            .map(|at| looked[*at].well.as_deref().unwrap_or(&looked[*at].name))
            .collect();
        match found.doubt {
            Some(Doubt::FewSamples) => {
                notes.push("Too few samples have enough cells to compare them. Pick the controls yourself.".to_owned());
            }
            Some(Doubt::FewDetectors) => notes.push(
                "These samples have too few detectors to tell colors apart. Pick the controls yourself.".to_owned(),
            ),
            Some(Doubt::NoColour) => notes.push(
                "Unsure: no color sets some of these samples apart from the others, so either all or none may be stained. Pick the controls yourself, or look among more samples."
                    .to_owned(),
            ),
            Some(Doubt::SeveralStains) => notes.push(format!(
                "Unsure: the samples carry several stains at once, and FlowGo cannot tell their mixtures from single stains. Pick the controls yourself.{}",
                if simple.is_empty() || simple.len() * 2 > looked.len() {
                    String::new()
                } else {
                    format!(
                        " They should be among the samples that show one stain or none: {}.",
                        simple.join(", ")
                    )
                }
            )),
            Some(Doubt::MixedCells) if found.colours.is_empty() => notes.push(
                "Unsure: the cells differ from sample to sample in more ways than a few stains explain, so nothing is proposed. Pick the controls yourself."
                    .to_owned(),
            ),
            Some(Doubt::MixedCells) => notes.push(
                "Unsure which samples are unstained: the cells differ from sample to sample in more ways than their stains, so none are proposed. Pick the unstained ones yourself."
                    .to_owned(),
            ),
            Some(Doubt::NoPlain) => notes.push(
                "Unsure which samples are unstained: each shows a color. Pick the unstained ones yourself, or look among more samples."
                    .to_owned(),
            ),
            None => {}
        }
        let unread = members.len() - looked.len();
        if unread + found.empty.len() > 0 {
            notes.push(format!(
                "{} left out: too few cells, or a file that cannot be read or has other detectors.",
                match unread + found.empty.len() {
                    1 => "1 sample was".to_owned(),
                    n => format!("{n} samples were"),
                }
            ));
        }
        Ok(Proposal {
            source: if controls.is_empty() { "none" } else { "cells" },
            map: None,
            controls,
            asked: Vec::new(),
            notes,
            maps,
        })
    }

    /// Unmixes a plate in one step: controls, matrix, and the matrix given
    /// to the plate's samples, as one step of undo.
    ///
    /// Nothing is stored when no matrix can be built. A weak or poor
    /// control does not stop the step; the reply says so.
    pub fn comp_unmix(&self, arguments: UnmixArgs) -> Result<UnmixReply, AppError> {
        if arguments.samples.is_empty() {
            return Err(AppError::invalid("Pick the samples to unmix."));
        }
        let mut notes = Vec::new();
        let given = self.members(
            &arguments
                .controls
                .iter()
                .map(|control| control.sample)
                .collect::<Vec<u64>>(),
        )?;
        let mut controls: Vec<Proposed> = arguments
            .controls
            .iter()
            .zip(given)
            .map(|(control, member)| Proposed {
                control: control.clone(),
                name: member.name,
                well: member.well,
                why: "Picked.".to_owned(),
                says: None,
                elsewhere: false,
            })
            .collect();
        let named_map = arguments.map.as_deref().filter(|name| !name.trim().is_empty());
        if named_map.is_some() || arguments.by.is_some() || controls.is_empty() {
            let proposal = self.comp_propose(&ProposeArgs {
                samples: arguments.samples.clone(),
                map: named_map.map(str::to_owned),
                by: arguments.by,
                stains: arguments.stains.clone(),
                // What the cells show is for a person to confirm first.
                cells: false,
                beside: Vec::new(),
            })?;
            notes.extend(proposal.notes);
            notes.extend(proposal.asked.iter().map(|asked| {
                format!(
                    "The plate map says {} for {}, which FlowGo cannot read, so {} not used as {}.",
                    asked.text,
                    if asked.samples == 1 {
                        "1 sample".to_owned()
                    } else {
                        format!("{} samples", asked.samples)
                    },
                    if asked.samples == 1 { "it was" } else { "they were" },
                    if asked.samples == 1 {
                        "a control"
                    } else {
                        "controls"
                    },
                )
            }));
            for proposed in proposal.controls {
                if !arguments.leave_out.contains(&proposed.control.sample)
                    && !controls
                        .iter()
                        .any(|known| known.control.sample == proposed.control.sample)
                {
                    controls.push(proposed);
                }
            }
        }
        if controls.is_empty() {
            return Err(AppError::invalid(format!(
                "FlowGo found no controls for these samples, so nothing was unmixed. {}",
                notes.join(" ")
            )));
        }
        let specs: Vec<ControlSpec> = controls.iter().map(|c| c.control.clone()).collect();
        let method = match arguments.method {
            Some(method) => method,
            None => {
                self.comp_channels(&ChannelArgs {
                    samples: vec![specs[0].sample],
                })?
                .method
            }
        };
        let autofluorescence = arguments.autofluorescence.unwrap_or(method == Method::Spectral);
        let preview = self.comp_run(&RunArgs {
            controls: specs.clone(),
            method,
            autofluorescence,
            name: arguments.name.clone(),
            samples: arguments.samples.clone(),
        })?;
        let Some(matrix) = preview.matrix.clone() else {
            return Err(AppError::invalid(format!(
                "No matrix could be built, so nothing was unmixed. {}",
                preview.problem.clone().unwrap_or_default()
            )));
        };
        let report = self.comp_apply(ApplyArgs {
            matrix,
            samples: arguments.samples.clone(),
            setup: Setup {
                controls: specs,
                autofluorescence,
                quality: preview.quality.clone(),
            },
            hold: arguments.hold,
        })?;
        if report.held.is_some() {
            return Ok(UnmixReply {
                controls,
                preview,
                report,
                saved_map: None,
                notes,
            });
        }

        let mut saved_map = None;
        if let Some(name) = arguments
            .save_map
            .as_deref()
            .filter(|name| !name.trim().is_empty())
        {
            let on_plate: Vec<&Proposed> = controls
                .iter()
                .filter(|c| arguments.samples.contains(&c.control.sample) && c.well.is_some())
                .collect();
            let elsewhere = controls.len() - on_plate.len();
            if on_plate.is_empty() {
                notes.push(format!(
                    "The control map {} was not kept: none of the controls is a well of the samples that were unmixed.",
                    name.trim()
                ));
            } else {
                let entries = on_plate
                    .iter()
                    .map(|c| MapEntry {
                        well: c.well.clone().unwrap_or_default(),
                        usage: c.control.usage,
                        stain: c.control.stain.clone(),
                        detector: c.control.detector.clone(),
                    })
                    .collect();
                self.comp_map_save(ControlMap {
                    name: name.to_owned(),
                    entries,
                })?;
                saved_map = Some(name.trim().to_owned());
                if elsewhere > 0 {
                    notes.push(format!(
                        "{elsewhere} of the controls {} not among the samples that were unmixed, or {} no well, and {} not in the control map {}. Pick {} again for the next plate.",
                        if elsewhere == 1 { "is" } else { "are" },
                        if elsewhere == 1 { "has" } else { "have" },
                        if elsewhere == 1 { "is" } else { "are" },
                        name.trim(),
                        if elsewhere == 1 { "it" } else { "them" },
                    ));
                }
            }
        }
        Ok(UnmixReply {
            controls,
            preview,
            report,
            saved_map,
            notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wells_are_compared_without_their_spelling() {
        assert_eq!(well_key("a01"), "A1");
        assert_eq!(well_key(" A1 "), "A1");
        assert_eq!(well_key("H12"), "H12");
        assert_eq!(well_key("AA03"), "AA3");
        assert_ne!(well_key("A10"), well_key("A1"));
        assert_eq!(well_key("tube 3"), "TUBE 3");
    }

    #[test]
    fn stains_are_found_as_whole_words_only() {
        let known: Vec<String> = ["PE", "PE-Cy7", "FITC", "APC"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(stains_named("Comp PE.fcs", &known), vec!["PE"]);
        assert_eq!(stains_named("single_stain_pe-cy7", &known), vec!["PE-Cy7"]);
        assert_eq!(stains_named("PE Cy7 beads", &known), vec!["PE-Cy7"]);
        assert_eq!(stains_named("CD3 FITC CD4 PE", &known), vec!["PE", "FITC"]);
        assert!(stains_named("PEPTIDE 3", &known).is_empty());
        assert!(stains_named("Sample_001", &known).is_empty());
    }
}
