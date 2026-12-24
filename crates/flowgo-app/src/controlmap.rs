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
//!   else from what the samples' names say. It reads no events and stores
//!   nothing.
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

use std::fs;
use std::path::PathBuf;

use flowgo_comp::auto::{self, Channels};
use flowgo_fcs::FcsFile;
use serde::{Deserialize, Serialize};

use crate::comp::{
    ApplyArgs, ChannelArgs, CompReport, ControlSpec, ControlUse, Method, Preview, RunArgs, Setup,
};
use crate::error::AppError;
use crate::session::Session;

/// The most control maps that are kept.
const MAPS_LIMIT: usize = 200;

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

/// The arguments of `comp.propose`.
#[derive(Debug, Clone, Deserialize)]
pub struct ProposeArgs {
    /// The samples of the plate.
    pub samples: Vec<u64>,
    /// The control map to go by. Without one the samples' names decide.
    #[serde(default)]
    pub map: Option<String>,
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
}

/// The reply of `comp.propose`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Proposal {
    /// Where the proposal comes from: "map", "names" or "none".
    pub source: &'static str,
    /// The control map that was used.
    pub map: Option<String>,
    /// The controls, in the samples' order.
    pub controls: Vec<Proposed>,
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
struct Member {
    id: u64,
    name: String,
    well: Option<String>,
    /// The name and the keywords that may say what the sample is.
    texts: Vec<String>,
    path: String,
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

    fn members(&self, samples: &[u64]) -> Result<Vec<Member>, AppError> {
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
                    texts,
                    path: record.path.clone(),
                })
            })
            .collect()
    }

    /// Which of `samples` FlowGo would take as controls, and why. Reads no
    /// events and stores nothing.
    pub fn comp_propose(&self, arguments: &ProposeArgs) -> Result<Proposal, AppError> {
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
                notes,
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
                });
            }
        }
        if controls.is_empty() {
            notes.push(
                "The samples' names do not say which are controls. Pick the control wells and say what each is for; they can then be kept as a control map for the next plate."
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
            })
            .collect();
        let named_map = arguments.map.as_deref().filter(|name| !name.trim().is_empty());
        if named_map.is_some() || controls.is_empty() {
            let proposal = self.comp_propose(&ProposeArgs {
                samples: arguments.samples.clone(),
                map: named_map.map(str::to_owned),
            })?;
            notes.extend(proposal.notes);
            for proposed in proposal.controls {
                if !controls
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
