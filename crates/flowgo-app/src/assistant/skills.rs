//! The skills that come with FlowGo: written procedures for whole jobs, so
//! that a model needs no more than the skill and FlowGo's tools to do them.
//!
//! Each is one `SKILL.md` under `crates/flowgo-app/skills`, built into the
//! program. An agent gets them three ways: from the `read_skill` tool, as
//! MCP prompts, and as files ([`save`]) for an agent with a skills folder of
//! its own.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{AppError, Session};

/// One skill.
#[derive(Debug, Clone, Copy)]
pub struct Skill {
    /// Its name, which is also its folder's.
    pub name: &'static str,
    /// The whole `SKILL.md`.
    pub text: &'static str,
}

macro_rules! skill {
    ($name:literal) => {
        Skill {
            name: $name,
            text: include_str!(concat!("../../skills/", $name, "/SKILL.md")),
        }
    };
}

/// Every skill, the whole job first.
pub const ALL: [Skill; 8] = [
    skill!("flowgo-plate-results"),
    skill!("flowgo-unmix-plate"),
    skill!("flowgo-gate-plate"),
    skill!("flowgo-results-table"),
    skill!("flowgo-check-plate"),
    skill!("flowgo-layouts"),
    skill!("flowgo-plate-map"),
    skill!("flowgo-qfacs"),
];

impl Skill {
    /// The front matter and what follows it.
    fn parts(&self) -> (&'static str, &'static str) {
        self.text
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .unwrap_or(("", self.text))
    }

    /// When to use it, in one line.
    pub fn description(&self) -> &'static str {
        self.parts()
            .0
            .lines()
            .find_map(|line| line.strip_prefix("description:"))
            .unwrap_or("")
            .trim()
    }

    /// The procedure, without the front matter.
    pub fn body(&self) -> &'static str {
        self.parts().1.trim()
    }

    /// Its heading.
    pub fn title(&self) -> &'static str {
        self.body()
            .lines()
            .find_map(|line| line.strip_prefix("# "))
            .unwrap_or(self.name)
    }
}

/// The skill of this name; the `flowgo-` in front may be left out.
pub fn find(name: &str) -> Option<&'static Skill> {
    let name = name.trim();
    ALL.iter()
        .find(|skill| skill.name == name || skill.name.strip_prefix("flowgo-") == Some(name))
}

/// The skills' names.
pub fn names() -> Vec<&'static str> {
    ALL.iter().map(|skill| skill.name).collect()
}

/// What `read_skill` says of itself: each skill and when to use it.
pub fn tool_description() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        let list: Vec<String> = ALL
            .iter()
            .map(|skill| format!("{}: {}", skill.name, skill.description()))
            .collect();
        format!(
            "FlowGo's written procedure for a whole job, step by step. Read the one that fits before you start, and follow it. {}",
            list.join(" ")
        )
    })
}

/// `read_skill`.
pub fn read(name: &str) -> Result<Value, AppError> {
    find(name)
        .map(|skill| json!({ "skill": skill.name, "procedure": skill.body() }))
        .ok_or_else(|| {
            AppError::not_found(format!(
                "FlowGo has no skill {name}. The skills are {}.",
                names().join(", ")
            ))
        })
}

/// A skill as the interface lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkillRow {
    /// Its name.
    pub name: &'static str,
    /// Its heading.
    pub title: &'static str,
    /// When to use it.
    pub description: &'static str,
}

/// `assistant.skills`.
pub fn rows() -> Vec<SkillRow> {
    ALL.iter()
        .map(|skill| SkillRow {
            name: skill.name,
            title: skill.title(),
            description: skill.description(),
        })
        .collect()
}

/// `assistant.skills_save` arguments.
#[derive(Debug, Deserialize)]
pub struct SaveArgs {
    /// The folder to put the skills' own folder in.
    pub folder: PathBuf,
}

/// `assistant.skills_save` reply.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Saved {
    /// The folder made, which holds one folder per skill.
    pub folder: PathBuf,
    /// How many skills it holds.
    pub skills: usize,
}

/// Writes every skill as `flowgo-skills-<version>/<name>/SKILL.md`. A file
/// that is there already and says something else is somebody's own edit, so
/// nothing is written then.
pub fn save(session: &Session, arguments: &SaveArgs) -> Result<Saved, AppError> {
    let io = |what: &PathBuf, e: std::io::Error| {
        AppError::new("io", format!("{} cannot be written: {e}", what.display()))
    };
    let folder = arguments
        .folder
        .join(format!("flowgo-skills-{}", session.config.version));
    let files: Vec<(PathBuf, &str)> = ALL
        .iter()
        .map(|skill| (folder.join(skill.name).join("SKILL.md"), skill.text))
        .collect();
    if let Some((edited, _)) = files
        .iter()
        .find(|(path, text)| fs::read(path).is_ok_and(|there| there != text.as_bytes()))
    {
        return Err(AppError::invalid(format!(
            "{} was changed since FlowGo wrote it, so nothing was replaced. Pick another folder.",
            edited.display()
        )));
    }
    for (path, text) in &files {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| io(path, e))?;
        }
        fs::write(path, text).map_err(|e| io(path, e))?;
    }
    Ok(Saved {
        folder,
        skills: files.len(),
    })
}
