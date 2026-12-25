//! Controls taken from the plate map: which wells it calls unstained, dyed
//! with the live/dead dye only, or stained with one known dye.
//!
//! `comp.propose` asks this before the samples' names, because a plate map
//! is what the person wrote about the wells ([`crate::platemap`]). It reads
//! the columns that are named after a stain, an antibody or a dye. A text
//! that holds one known dye ([`flowgo_comp::dyes`]) makes its well a control
//! of that dye, whatever antibody the dye is on: the engine grades the wells
//! and leaves out the dim ones ([`flowgo_comp::quality`]). A text that
//! cannot be read is asked about and never guessed.
//!
//! Wells elsewhere in the workspace count where the plate lacks its own:
//! unstained ones when it has few, and a stain's when a well of the plate
//! carries the stain and none holds it alone.

use std::collections::{BTreeMap, BTreeSet};

use flowgo_comp::auto::Channels;
use flowgo_comp::dyes::Dye;
use flowgo_fcs::FcsFile;
use serde::Serialize;

use crate::comp::{ControlSpec, ControlUse};
use crate::controlmap::{Member, Proposal, Proposed};
use crate::error::AppError;
use crate::session::Session;

/// The most controls of one stain that are proposed: a whole plate. Which
/// of them are bright cannot be known without reading them, so a short list
/// could miss the ones that matter.
const STAIN_LIMIT: usize = 96;
/// The most unstained controls that are proposed.
const PLAIN_LIMIT: usize = 48;
/// With fewer unstained wells than this, those of other plates are added.
/// They stand for the glow of every kind of cell on the plate, and a dye
/// that is dim on most cells is found by comparing with them.
const PLAIN_ENOUGH: usize = 12;

/// The name of the live/dead dye when the map does not say which it is.
const LIVE_DEAD: &str = "Live/Dead";

/// What a person answers for a text that names no control.
const NOT_A_CONTROL: &str = "not a control";

/// Words in the name of a column that says what a well was stained with.
const STAIN_COLUMNS: [&str; 15] = [
    "stain",
    "stains",
    "stained",
    "staining",
    "antibody",
    "antibodies",
    "ab",
    "abs",
    "dye",
    "dyes",
    "fluorophore",
    "fluorochrome",
    "conjugate",
    "primary",
    "secondary",
];

/// Words that make such a column one of amounts or labels instead.
const AMOUNT_COLUMNS: [&str; 20] = [
    "conc",
    "concentration",
    "dose",
    "dilution",
    "volume",
    "vol",
    "amount",
    "lot",
    "clone",
    "time",
    "ug",
    "ng",
    "µg",
    "μg",
    "ul",
    "ml",
    "nm",
    "um",
    "titer",
    "titration",
];

/// A text of the plate map's stain columns that could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AskedStain {
    /// The text.
    pub text: String,
    /// How many samples have it.
    pub samples: usize,
    /// The wells of the first few, or their names.
    pub wells: Vec<String>,
}

/// What a text says a well holds.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Says {
    /// Nothing at all.
    Nothing,
    /// Cells without a stain.
    Unstained,
    /// The live/dead dye alone, by its name when that is said.
    LiveDead(Option<&'static str>),
    /// One stain, perhaps with the live/dead dye.
    Stain(String),
    /// Several stains, or a text that calls the well a sample.
    Sample,
    /// Something that takes a person to read.
    Unclear,
}

/// A text of the map, read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reading {
    says: Says,
    /// The known dyes it names, without live/dead ones.
    dyes: Vec<&'static str>,
    /// Whether it speaks of a live/dead dye.
    live_dead: bool,
}

/// The words of a text, in lower case.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether a column of the plate map says what a well was stained with.
fn is_stain_column(name: &str) -> bool {
    let words = words(name);
    let holds = |known: &[&str]| words.iter().any(|word| known.contains(&word.as_str()));
    holds(&STAIN_COLUMNS) && !holds(&AMOUNT_COLUMNS)
}

/// Whether a cell of the map stands for "nothing here".
fn is_blank(value: &str) -> bool {
    let value = value.trim().to_lowercase();
    ["", "-", "–", "none", "no", "n/a", "na"].contains(&value.as_str())
}

/// What the stain columns say of a sample, as one text.
fn stain_text(labels: &BTreeMap<String, String>) -> String {
    let all: Vec<&str> = labels
        .iter()
        .filter(|(name, _)| is_stain_column(name))
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
        .collect();
    let said: Vec<&str> = all.iter().copied().filter(|value| !is_blank(value)).collect();
    if said.is_empty() {
        // "None" may mean no stain or no cells, so it is kept and asked.
        return all.first().map_or(String::new(), |first| (*first).to_owned());
    }
    said.join(", ")
}

/// Takes the words of an unstained well out of `words` and tells whether
/// there were any. A blank or a negative control may be something else.
fn take_unstained(words: &mut Vec<String>) -> bool {
    let before = words.len();
    for pair in [
        ["no", "stain"],
        ["not", "stained"],
        ["cells", "only"],
        ["beads", "only"],
    ] {
        while let Some(at) = words
            .windows(2)
            .position(|two| two[0] == pair[0] && two[1] == pair[1])
        {
            words.drain(at..at + 2);
        }
    }
    words.retain(|word| {
        !(["unstain", "nostain", "autofluor"]
            .iter()
            .any(|start| word.starts_with(start))
            || ["unst", "uns"].contains(&word.as_str()))
    });
    words.len() < before
}

/// Whether the plate map, or else the name of its file, says of a sample that
/// it holds cells without any stain.
pub(crate) fn says_unstained(labels: &BTreeMap<String, String>, name: &str) -> bool {
    let text = stain_text(labels);
    if text.is_empty() {
        take_unstained(&mut words(name))
    } else {
        read(&text).says == Says::Unstained
    }
}

/// Whether the words speak of a live/dead dye, by its maker's name or by
/// what it is for.
fn speaks_of_live_dead(words: &[String]) -> bool {
    let known = ["livedead", "viability", "zombie", "fvd", "fvs", "ld"];
    words
        .iter()
        .any(|word| known.contains(&word.as_str()) || word.starts_with("fvs") || word.starts_with("fvd"))
        || words
            .windows(2)
            .any(|two| (two[0] == "l" && two[1] == "d") || (two[0] == "live" && two[1] == "dead"))
        || words.windows(2).any(|two| {
            (two[0] == "ghost" && two[1] == "dye") || (two[0] == "fixable" && two[1].starts_with("viab"))
        })
}

/// Reads a text of the map.
fn read(text: &str) -> Reading {
    let mut rest = words(text);
    let (named, mut unknown) = Dye::all_named(text);
    let live_dead_dyes: Vec<&'static str> = named
        .iter()
        .filter(|dye| dye.viability())
        .map(|dye| dye.name)
        .collect();
    let dyes: Vec<&'static str> = named
        .iter()
        .filter(|dye| !dye.viability())
        .map(|dye| dye.name)
        .collect();
    let live_dead = !live_dead_dyes.is_empty() || speaks_of_live_dead(&rest);
    let done = |says| Reading {
        says,
        dyes: dyes.clone(),
        live_dead,
    };
    if rest.is_empty() {
        return done(if text.trim().is_empty() {
            Says::Nothing
        } else {
            Says::Unclear
        });
    }
    let unstained = take_unstained(&mut rest);
    let has = |known: &[&str]| rest.iter().any(|word| known.contains(&word.as_str()));
    // A fluorescence-minus-one well holds every dye but the one it names.
    if has(&["fmo", "full", "fully"]) || dyes.len() > 1 {
        return done(Says::Sample);
    }
    if has(&["no", "not", "without", "minus", "except"])
        || rest.windows(2).any(|two| two[0] == "w" && two[1] == "o")
    {
        return done(Says::Unclear);
    }
    if live_dead && dyes.is_empty() {
        // A live/dead dye with a maker's number after it is still one.
        unknown = false;
    }
    if unknown || (unstained && !dyes.is_empty()) {
        return done(Says::Unclear);
    }
    // "CD19-PE + CD45": the second stain has a dye that is not said. A first
    // antibody with a dyed second one is one stain.
    let second = has(&["secondary", "2nd", "2ry", "anti"]);
    let silent = text.split(['+', '&']).any(|part| {
        let mut own = words(part);
        take_unstained(&mut own);
        !own.is_empty() && Dye::all_named(part).0.is_empty() && !speaks_of_live_dead(&own)
    });
    let parts = text.contains(['+', '&']);
    match dyes.as_slice() {
        [_] if parts && silent && !second => done(Says::Unclear),
        [dye] => done(Says::Stain((*dye).to_owned())),
        _ if live_dead && parts && silent => done(Says::Unclear),
        _ if live_dead => match live_dead_dyes.as_slice() {
            [] => done(Says::LiveDead(None)),
            [dye] => done(Says::LiveDead(Some(dye))),
            _ => done(Says::Unclear),
        },
        _ if unstained => done(Says::Unstained),
        _ => done(Says::Unclear),
    }
}

/// A person's answer for a text that could not be read, or was read wrong.
fn answered(answer: &str) -> Reading {
    let answer = answer.trim();
    if answer.is_empty() || answer.eq_ignore_ascii_case(NOT_A_CONTROL) {
        return Reading {
            says: Says::Sample,
            dyes: Vec::new(),
            live_dead: false,
        };
    }
    let mut reading = read(answer);
    if !matches!(reading.says, Says::Unstained | Says::LiveDead(_) | Says::Stain(_)) {
        reading.says = Says::Stain(answer.to_owned());
    }
    reading
}

/// A sample with what the map says of it.
struct Well<'a> {
    member: &'a Member,
    text: String,
    reading: Reading,
}

fn read_all<'a>(members: &'a [Member], answers: &BTreeMap<String, String>) -> Vec<Well<'a>> {
    members
        .iter()
        .map(|member| {
            let text = stain_text(&member.labels);
            let reading = match answers.get(&text.to_lowercase()) {
                Some(answer) if !text.is_empty() => answered(answer),
                _ => read(&text),
            };
            Well {
                member,
                text,
                reading,
            }
        })
        .collect()
}

/// At most `limit` of `wells`, at even steps.
fn some<'w, 'a>(wells: Vec<&'w Well<'a>>, limit: usize) -> Vec<&'w Well<'a>> {
    let count = wells.len();
    if count <= limit {
        return wells;
    }
    wells
        .into_iter()
        .enumerate()
        .filter(|(at, _)| (at + 1) * limit / count > at * limit / count)
        .map(|(_, well)| well)
        .collect()
}

/// The texts no answer is known for, the most common first.
fn asked<'w, 'a: 'w>(wells: impl Iterator<Item = &'w Well<'a>>) -> Vec<AskedStain> {
    let mut found: Vec<AskedStain> = Vec::new();
    for well in wells.filter(|well| well.reading.says == Says::Unclear) {
        let place = well
            .member
            .well
            .clone()
            .unwrap_or_else(|| well.member.name.clone());
        match found
            .iter_mut()
            .find(|one| one.text.eq_ignore_ascii_case(&well.text))
        {
            Some(known) => {
                known.samples += 1;
                if known.wells.len() < 6 {
                    known.wells.push(place);
                }
            }
            None => found.push(AskedStain {
                text: well.text.clone(),
                samples: 1,
                wells: vec![place],
            }),
        }
    }
    found.sort_by_key(|one| std::cmp::Reverse(one.samples));
    found
}

fn detectors_of(path: &str) -> Option<Vec<String>> {
    let file = FcsFile::open(path).ok()?;
    let detectors = Channels::of(&file).detectors_of(&file);
    Some(detectors.into_iter().map(|detector| detector.name).collect())
}

fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// Whether the plate map of these samples has a column for stains.
pub(crate) fn names_stains(members: &[Member]) -> bool {
    members
        .iter()
        .any(|member| member.labels.keys().any(|name| is_stain_column(name)))
}

/// Why a plate map gives no controls, when it has no column for stains.
/// `None` when the samples have no plate map.
pub(crate) fn no_stain_column(members: &[Member]) -> Option<String> {
    let columns = crate::platemap::label_names(members.iter().flat_map(|member| member.labels.keys()));
    if columns.is_empty() {
        return None;
    }
    let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
    Some(format!(
        "The plate map has no column that says what the wells were stained with, only {}. Name that column Stain and FlowGo takes the controls from it.",
        listed(&columns)
    ))
}

impl Session {
    /// The controls the plate map names for `samples`.
    pub(crate) fn propose_from_plate_map(
        &self,
        samples: &[u64],
        answers: &BTreeMap<String, String>,
        maps: Vec<String>,
    ) -> Result<Proposal, AppError> {
        let answers: BTreeMap<String, String> = answers
            .iter()
            .map(|(text, answer)| (text.trim().to_lowercase(), answer.clone()))
            .collect();
        let here = self.members(samples)?;
        let picked: BTreeSet<u64> = samples.iter().copied().collect();
        let others: Vec<u64> = self
            .sample_ids()?
            .into_iter()
            .filter(|id| !picked.contains(id))
            .collect();
        let there = self.members(&others)?;
        let (here, there) = (read_all(&here, &answers), read_all(&there, &answers));

        // The dye may be named in some wells only.
        let live_dead_names: BTreeSet<&str> = here
            .iter()
            .chain(&there)
            .filter_map(|well| match well.reading.says {
                Says::LiveDead(name) => name,
                _ => None,
            })
            .collect();
        let live_dead = match live_dead_names.iter().collect::<Vec<_>>().as_slice() {
            [only] => **only,
            _ => LIVE_DEAD,
        };
        // What each control is for: `None` is unstained.
        let use_of = |well: &Well<'_>| -> Option<Option<String>> {
            match &well.reading.says {
                Says::Unstained => Some(None),
                Says::LiveDead(name) => Some(Some(name.unwrap_or(live_dead).to_owned())),
                Says::Stain(name) => Some(Some(name.clone())),
                Says::Nothing | Says::Sample | Says::Unclear => None,
            }
        };

        // Stains by name whatever its case, in the order they come.
        let mut own: Vec<(String, Vec<&Well<'_>>)> = Vec::new();
        let mut plain = Vec::new();
        for well in &here {
            match use_of(well) {
                Some(None) => plain.push(well),
                Some(Some(stain)) => match own.iter_mut().find(|(name, _)| name.eq_ignore_ascii_case(&stain))
                {
                    Some((_, wells)) => wells.push(well),
                    None => own.push((stain, vec![well])),
                },
                None => {}
            }
        }
        let has = |own: &[(String, Vec<&Well<'_>>)], stain: &str| {
            own.iter().any(|(name, _)| name.eq_ignore_ascii_case(stain))
        };
        let mut notes = Vec::new();

        // Dyes the plate carries and has no control for.
        let mut wanted: Vec<String> = Vec::new();
        for well in &here {
            for dye in &well.reading.dyes {
                if !has(&own, dye) && !wanted.iter().any(|name| name == dye) {
                    wanted.push((*dye).to_owned());
                }
            }
        }
        let is_live_dead = |well: &&Well<'_>| matches!(well.reading.says, Says::LiveDead(_));
        if here.iter().any(|well| well.reading.live_dead) && !here.iter().any(|well| is_live_dead(&well)) {
            wanted.push(live_dead.to_owned());
        }
        let mut missing: Vec<&str> = Vec::new();
        for stain in &wanted {
            let wells: Vec<&Well<'_>> = there
                .iter()
                .filter(|well| {
                    use_of(well)
                        .flatten()
                        .is_some_and(|name| name.eq_ignore_ascii_case(stain))
                })
                .collect();
            if wells.is_empty() {
                missing.push(stain);
            } else {
                notes.push(format!(
                    "No well of these samples holds {stain} alone, so the wells of other plates that do are proposed."
                ));
                own.push((stain.clone(), wells));
            }
        }
        if !missing.is_empty() {
            notes.push(format!(
                "The plate map names no well that holds {} alone, here or on another plate. Without a control its light ends up in the other stains.",
                listed(&missing)
            ));
        }
        if !here.iter().any(|well| well.reading.live_dead) && there.iter().any(|well| is_live_dead(&well)) {
            notes.push(
                "Other plates of the workspace have wells with the live/dead dye only, and the plate map does not name the dye for these samples. If they carry it too, add those wells as controls."
                    .to_owned(),
            );
        }

        let few = plain.len();
        let mut plain = some(plain, PLAIN_LIMIT);
        if few < PLAIN_ENOUGH {
            let more: Vec<&Well<'_>> = there.iter().filter(|well| use_of(well) == Some(None)).collect();
            if !more.is_empty() {
                notes.push(match few {
                    0 => "These samples have no unstained well, so those of other plates are proposed.".to_owned(),
                    _ => format!(
                        "These samples have only {few} unstained {}, so those of other plates are proposed too.",
                        if few == 1 { "well" } else { "wells" }
                    ),
                });
            }
            plain.extend(some(more, PLAIN_LIMIT - few));
        }
        // Texts elsewhere matter only when they may hold what is missing.
        let mut asks = asked(here.iter());
        if plain.is_empty() || !missing.is_empty() {
            asks = asked(here.iter().chain(&there));
        }

        let detectors = here.iter().find_map(|well| detectors_of(&well.member.path));
        let mut unfit = 0;
        let mut controls = Vec::new();
        let mut propose = |well: &Well<'_>, stain: Option<&str>| {
            // Controls of one matrix must share their detectors.
            let own = detectors_of(&well.member.path);
            if own.is_none() || own != detectors {
                unfit += 1;
                return;
            }
            let elsewhere = !picked.contains(&well.member.id);
            controls.push(Proposed {
                control: ControlSpec {
                    sample: well.member.id,
                    usage: if stain.is_some() {
                        ControlUse::Stain
                    } else {
                        ControlUse::Unstained
                    },
                    stain: stain.map(str::to_owned),
                    detector: None,
                },
                name: well.member.name.clone(),
                well: well.member.well.clone(),
                why: format!(
                    "The plate map says {}{}.",
                    well.text,
                    if elsewhere { ", on another plate" } else { "" }
                ),
                says: Some(well.text.clone()),
                elsewhere,
            });
        };
        for well in &plain {
            propose(well, None);
        }
        for (stain, wells) in own {
            let count = wells.len();
            let texts: BTreeSet<String> = wells.iter().map(|well| well.text.to_lowercase()).collect();
            let wells = some(wells, STAIN_LIMIT);
            if wells.len() < count {
                notes.push(format!(
                    "{count} wells hold {stain} alone; {} of them, evenly spaced, are proposed.",
                    wells.len()
                ));
            } else if texts.len() > 1 {
                notes.push(format!(
                    "Every well with {stain} as its only stain is proposed, whatever the antibody. FlowGo uses the bright ones that agree and leaves the others out."
                ));
            }
            for well in wells {
                propose(well, Some(&stain));
            }
        }
        if unfit > 0 {
            notes.push(format!(
                "{} left out: a file that cannot be read or has other detectors.",
                if unfit == 1 {
                    "1 well was".to_owned()
                } else {
                    format!("{unfit} wells were")
                }
            ));
        }
        if !controls
            .iter()
            .any(|one| one.control.usage == ControlUse::Unstained)
        {
            notes.push(
                "The plate map names no unstained well. Pick one, here or on another plate.".to_owned(),
            );
        }
        if !controls.iter().any(|one| one.control.usage == ControlUse::Stain) {
            notes.push("The plate map names no well with one known dye as its only stain.".to_owned());
        }
        Ok(Proposal {
            source: "plate_map",
            map: None,
            controls,
            asked: asks,
            notes,
            maps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stain(text: &str) -> Says {
        Says::Stain(text.to_owned())
    }

    #[test]
    fn a_text_with_one_known_dye_is_a_control_of_it() {
        for text in [
            "PE",
            "CD3-PE",
            "IgG-PE",
            "PE secondary only",
            "Clone X + PE secondary",
            "anti-CD19 (mouse) + anti-mouse PE",
            "CD3 PE + L/D",
            "CD3-PE + Zombie NIR",
            "CD3-PE w/ L/D",
            "single stain PE",
        ] {
            assert_eq!(read(text).says, stain("PE"), "{text}");
        }
        assert_eq!(read("CD8 Brilliant Violet 421").says, stain("BV421"));
        assert_eq!(read("PE Cy7").says, stain("PE-Cy7"));
    }

    #[test]
    fn unstained_and_live_dead_wells_are_known() {
        for text in ["Unstained", "unstained cells", "No stain", "cells only", "UNST"] {
            assert_eq!(read(text).says, Says::Unstained, "{text}");
        }
        for text in [
            "L/D only",
            "Live/Dead",
            "LIVE DEAD only",
            "viability dye",
            "Unstained + L/D",
        ] {
            assert_eq!(read(text).says, Says::LiveDead(None), "{text}");
        }
        assert_eq!(read("Zombie NIR only").says, Says::LiveDead(Some("Zombie NIR")));
        assert_eq!(
            read("LIVE/DEAD Fixable Aqua").says,
            Says::LiveDead(Some("LIVE/DEAD Aqua"))
        );
    }

    #[test]
    fn a_well_with_several_stains_is_no_control() {
        for text in [
            "CD3 FITC + CD4 PE",
            "CD3-FITC/CD4-APC/L/D",
            "FMO PE",
            "Full stain",
            "Fully stained",
        ] {
            assert_eq!(read(text).says, Says::Sample, "{text}");
        }
        assert_eq!(read("CD3 FITC, CD4 PE").dyes, ["FITC", "PE"]);
    }

    #[test]
    fn a_doubtful_text_is_asked_about() {
        for text in [
            "not listed",
            "CD19",
            "Isotype",
            "Blank",
            "negative control",
            "none",
            "CD3-PE + CD45",
            "L/D + CD45",
            "CD3 PE-Vio 770",
            "CD3-PE, no L/D",
            "CD3-PE w/o L/D",
            "PE unstained",
            "DAPI only",
            "?",
        ] {
            assert_eq!(read(text).says, Says::Unclear, "{text}");
        }
        assert_eq!(read(" ").says, Says::Nothing);
    }

    #[test]
    fn stain_columns_are_told_by_their_names() {
        for name in ["Stain", "staining", "Primary antibody", "Ab", "Dye"] {
            assert!(is_stain_column(name), "{name}");
        }
        for name in [
            "Cell line",
            "Condition",
            "Antibody conc. (µg/mL)",
            "Stain time",
            "Label",
        ] {
            assert!(!is_stain_column(name), "{name}");
        }
        let labels = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect()
        };
        let two = labels(&[("Primary", "CD19"), ("Secondary", "PE"), ("Dose", "100")]);
        assert_eq!(read(&stain_text(&two)).says, stain("PE"));
        assert_eq!(
            stain_text(&labels(&[("Primary", "none"), ("Secondary", "PE")])),
            "PE"
        );
        assert_eq!(stain_text(&labels(&[("Stain", "None")])), "None");
    }

    #[test]
    fn an_answer_settles_a_text() {
        assert_eq!(answered("unstained").says, Says::Unstained);
        assert_eq!(answered("Not a control").says, Says::Sample);
        assert_eq!(answered("Live/Dead").says, Says::LiveDead(None));
        assert_eq!(answered("pe").says, stain("PE"));
        assert_eq!(answered("GFP").says, stain("GFP"));
    }
}
