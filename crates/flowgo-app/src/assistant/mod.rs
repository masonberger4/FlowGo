//! The assistant: an AI agent that works FlowGo through its own commands.
//!
//! Two ways in, both on this computer only:
//!
//! - **The tool server.** FlowGo serves its [tools] over MCP (the Model
//!   Context Protocol) at `http://127.0.0.1:<port>/mcp`, behind a bearer
//!   token. An agent such as Hermes Agent connects to it and drives the
//!   open workspace. See [`server`].
//! - **The Assistant panel.** The interface sends the conversation to
//!   `assistant.chat`, which passes it to an OpenAI-compatible endpoint:
//!   Hermes Agent's API server, which uses the tool server itself, or a
//!   model server such as Ollama or LM Studio, in which case FlowGo runs
//!   the model's tool calls here.
//!
//! Every tool is an ordinary engine command, so what an assistant does is
//! on screen, in the undo history and in the saved workspace, and a step
//! that removes work or replaces a file waits for the person's OK.

pub mod change_layout;
pub mod client;
pub mod layouts;
pub mod mcp;
pub mod platemap;
pub mod plates;
pub mod positive;
pub mod qfacs;
pub mod server;
pub mod skills;
pub mod steps;
pub mod tools;
pub mod workspaces;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{AppError, Session};

/// The activity entries kept for the panel.
const ACTIVITY_KEPT: usize = 200;

/// The most rounds of tool calls one panel message may take.
const MAX_ROUNDS: usize = 24;

/// How the panel's endpoint is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatMode {
    /// An agent, such as Hermes Agent, that calls FlowGo's tool server
    /// itself and answers with its last word.
    #[default]
    Agent,
    /// A plain model server: FlowGo sends the tools and runs the calls.
    Direct,
}

/// The assistant's settings, kept in `assistant.json` beside FlowGo's
/// other settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantSettings {
    /// Whether the tool server listens.
    pub server_enabled: bool,
    /// The tool server's port on 127.0.0.1.
    pub port: u16,
    /// The bearer token an agent must send to the tool server.
    pub token: String,
    /// The panel's OpenAI-compatible endpoint, up to and including `/v1`.
    pub chat_url: String,
    /// The endpoint's API key, if it asks for one.
    pub api_key: String,
    /// The model name sent to the endpoint.
    pub model: String,
    /// How the endpoint is used.
    pub mode: ChatMode,
    /// How long one answer may take, in seconds.
    pub timeout_secs: u64,
}

impl Default for AssistantSettings {
    fn default() -> AssistantSettings {
        AssistantSettings {
            server_enabled: false,
            port: 4370,
            token: String::new(),
            // Hermes Agent's API server, as `hermes gateway` starts it.
            chat_url: "http://127.0.0.1:8642/v1".into(),
            api_key: String::new(),
            model: "hermes-agent".into(),
            mode: ChatMode::Agent,
            timeout_secs: 600,
        }
    }
}

/// One tool call, for the panel's activity list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Activity {
    /// Its number, rising.
    pub seq: u64,
    /// When it finished, in milliseconds since 1970.
    pub at: u64,
    /// Who called it: `mcp` (an agent on the tool server) or `panel`.
    pub source: &'static str,
    /// The tool.
    pub tool: String,
    /// Its arguments.
    pub arguments: Value,
    /// Whether it failed.
    pub error: bool,
    /// Whether it was held back for the person's OK.
    pub held: bool,
    /// The start of its reply.
    pub summary: String,
}

/// Whether the tool server is listening.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ServerStatus {
    /// The port it listens on, when it does.
    pub listening: Option<u16>,
    /// Why it does not, when it should.
    pub problem: Option<String>,
}

/// The assistant's part of a [`Session`].
#[derive(Debug)]
pub struct AssistantState {
    file: PathBuf,
    settings: Mutex<AssistantSettings>,
    activity: Mutex<VecDeque<Activity>>,
    pub(crate) server: Mutex<ServerStatus>,
    /// The job an assistant has open: see [`AssistantState::begin_job`].
    job: Mutex<Option<OpenJob>>,
    /// The workspace that was open after the last tool call, by its number.
    seen: Mutex<u64>,
}

/// A job an assistant opened with `begin_job`.
#[derive(Debug, Clone)]
struct OpenJob {
    job: flowgo_journal::Job,
    /// When a tool last ran in it.
    used: std::time::Instant,
}

/// A job left open this long without a tool call is over: the assistant
/// that opened it has most likely gone, and later work must not join it.
const JOB_IDLE: std::time::Duration = std::time::Duration::from_secs(15 * 60);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A fresh random-enough token: a hash of the time, the process and an
/// address, which no web page can guess.
fn new_token(dir: &Path) -> String {
    let local = 0u8;
    let mut hash = Sha256::new();
    hash.update(format!(
        "{:?}{}{:p}{}",
        SystemTime::now(),
        std::process::id(),
        &local,
        dir.display()
    ));
    hash.finalize()
        .iter()
        .take(24)
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl AssistantState {
    /// Loads the settings kept in `dir`, or the defaults.
    pub fn load(dir: &Path) -> AssistantState {
        let file = dir.join("assistant.json");
        let mut settings: AssistantSettings = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if settings.token.is_empty() {
            settings.token = new_token(dir);
        }
        AssistantState {
            file,
            settings: Mutex::new(settings),
            activity: Mutex::new(VecDeque::new()),
            server: Mutex::new(ServerStatus::default()),
            job: Mutex::new(None),
            seen: Mutex::new(0),
        }
    }

    /// Opens a job: until [`end_job`](Self::end_job), the edits of an
    /// assistant's tools are one step of undo under `label`. A job that was
    /// open ends. Returns the label as it is kept.
    pub(crate) fn begin_job(&self, label: &str) -> String {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let label: String = label.trim().chars().take(80).collect();
        let label = if label.is_empty() {
            "Assistant's job".to_owned()
        } else {
            label
        };
        let key = format!(
            "{}-{}",
            now_ms(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        *self.job.lock().unwrap_or_else(PoisonError::into_inner) = Some(OpenJob {
            job: flowgo_journal::Job {
                key,
                label: label.clone(),
            },
            used: std::time::Instant::now(),
        });
        label
    }

    /// Ends the open job and returns its label, or `None` when none was
    /// open.
    pub(crate) fn end_job(&self) -> Option<String> {
        self.job
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .map(|open| open.job.label)
    }

    /// The open job, for a tool call that starts now.
    pub(crate) fn job(&self) -> Option<flowgo_journal::Job> {
        let mut slot = self.job.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.as_mut() {
            Some(open) if open.used.elapsed() <= JOB_IDLE => {
                open.used = std::time::Instant::now();
                Some(open.job.clone())
            }
            _ => {
                *slot = None;
                None
            }
        }
    }

    /// Notes the workspace that is open and says whether it is another one
    /// than after the last tool call. A first workspace is no change.
    pub(crate) fn moved_to(&self, opening: u64) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let before = std::mem::replace(&mut *seen, opening);
        before != 0 && before != opening
    }

    /// The settings now.
    pub fn settings(&self) -> AssistantSettings {
        self.settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn save(&self, settings: AssistantSettings) -> Result<(), AppError> {
        let text = serde_json::to_vec_pretty(&settings)?;
        if let Some(dir) = self.file.parent() {
            let _ = fs::create_dir_all(dir);
        }
        fs::write(&self.file, text)
            .map_err(|e| AppError::new("io", format!("The assistant's settings cannot be saved: {e}")))?;
        *self.settings.lock().unwrap_or_else(PoisonError::into_inner) = settings;
        Ok(())
    }

    fn record(&self, source: &'static str, tool: &str, arguments: &Value, outcome: &tools::Outcome) {
        let mut log = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
        let seq = log.back().map_or(1, |last| last.seq + 1);
        let summary: String = outcome.text.chars().take(240).collect();
        log.push_back(Activity {
            seq,
            at: now_ms(),
            source,
            tool: tool.to_string(),
            arguments: arguments.clone(),
            error: outcome.error,
            held: outcome.held,
            summary,
        });
        while log.len() > ACTIVITY_KEPT {
            log.pop_front();
        }
    }

    fn activity_after(&self, after: u64) -> Vec<Activity> {
        let log = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
        log.iter().filter(|a| a.seq > after).cloned().collect()
    }
}

/// Runs a tool for an assistant and records it.
pub fn call_tool(session: &Session, source: &'static str, name: &str, arguments: Value) -> tools::Outcome {
    let outcome = tools::call(session, name, arguments.clone());
    session.assistant.record(source, name, &arguments, &outcome);
    outcome
}

/// What the panel's settings view shows.
#[derive(Debug, Clone, Serialize)]
pub struct AssistantView {
    /// The settings.
    pub settings: AssistantSettings,
    /// The tool server's state.
    pub server: ServerStatus,
    /// The tool server's address.
    pub mcp_url: String,
    /// The lines to add to Hermes Agent's `~/.hermes/config.yaml`.
    pub hermes_config: String,
    /// The command that adds FlowGo to Claude Code.
    pub claude_code_command: String,
    /// The `mcpServers` entry for Claude Desktop's
    /// `claude_desktop_config.json`. Claude Desktop starts its local servers
    /// as programs, so the `mcp-remote` bridge (Node.js) carries it to the
    /// tool server; the token goes in `env` so that Windows keeps the
    /// header in one piece.
    pub claude_desktop_config: String,
    /// The number of tools.
    pub tools: usize,
    /// The skills that come with FlowGo.
    pub skills: Vec<skills::SkillRow>,
}

/// `assistant.get`.
pub fn view(session: &Session) -> AssistantView {
    let settings = session.assistant.settings();
    let server = session
        .assistant
        .server
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let mcp_url = format!("http://127.0.0.1:{}/mcp", settings.port);
    let hermes_config = format!(
        "mcp_servers:\n  flowgo:\n    url: \"{mcp_url}\"\n    headers:\n      Authorization: \"Bearer {}\"\n    timeout: 600\n",
        settings.token
    );
    let claude_code_command = format!(
        "claude mcp add --transport http --scope user flowgo {mcp_url} --header \"Authorization: Bearer {}\"",
        settings.token
    );
    let claude_desktop_config = serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "flowgo": {
                "command": "npx",
                "args": ["-y", "mcp-remote", mcp_url, "--header", "Authorization:${FLOWGO_AUTH}"],
                "env": { "FLOWGO_AUTH": format!("Bearer {}", settings.token) }
            }
        }
    }))
    .unwrap_or_default();
    AssistantView {
        settings,
        server,
        mcp_url,
        hermes_config,
        claude_code_command,
        claude_desktop_config,
        tools: tools::tools().len(),
        skills: skills::rows(),
    }
}

/// The settings the panel may change, each optional.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsChange {
    server_enabled: Option<bool>,
    port: Option<u16>,
    chat_url: Option<String>,
    api_key: Option<String>,
    model: Option<String>,
    mode: Option<ChatMode>,
    timeout_secs: Option<u64>,
    /// True for a new token, after which agents must be given it again.
    #[serde(default)]
    new_token: bool,
}

/// `assistant.set`.
pub fn change(session: &Session, change: SettingsChange) -> Result<AssistantView, AppError> {
    let mut settings = session.assistant.settings();
    if let Some(v) = change.server_enabled {
        settings.server_enabled = v;
    }
    if let Some(v) = change.port {
        if v < 1024 {
            return Err(AppError::invalid("Pick a port from 1024 to 65535."));
        }
        settings.port = v;
    }
    if let Some(v) = change.chat_url {
        let v = v.trim().trim_end_matches('/').to_string();
        client::Url::parse(&v)?;
        settings.chat_url = v;
    }
    if let Some(v) = change.api_key {
        settings.api_key = v.trim().to_string();
    }
    if let Some(v) = change.model {
        settings.model = v.trim().to_string();
    }
    if let Some(v) = change.mode {
        settings.mode = v;
    }
    if let Some(v) = change.timeout_secs {
        settings.timeout_secs = v.clamp(10, 7200);
    }
    if change.new_token {
        settings.token = new_token(&session.config.data_dir);
    }
    session.assistant.save(settings)?;
    Ok(view(session))
}

/// `assistant.activity` arguments.
#[derive(Debug, Default, Deserialize)]
pub struct ActivityArgs {
    /// Only entries after this number.
    #[serde(default)]
    after: u64,
}

/// `assistant.activity`: tool calls since `after`, and the tool server's
/// state, which the panel asks for while it is open.
pub fn activity(session: &Session, args: &ActivityArgs) -> Value {
    let server = session
        .assistant
        .server
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    json!({ "entries": session.assistant.activity_after(args.after), "server": server })
}

/// One message of the panel's conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    /// `user` or `assistant`.
    pub role: String,
    /// What was said.
    pub content: String,
}

/// `assistant.chat` arguments.
#[derive(Debug, Deserialize)]
pub struct ChatArgs {
    /// The conversation so far, the person's newest message last.
    messages: Vec<ChatMessage>,
}

/// `assistant.chat` reply.
#[derive(Debug, Serialize)]
pub struct ChatReply {
    /// The assistant's answer.
    pub content: String,
    /// The tool calls FlowGo ran for it (direct mode only; an agent's calls
    /// show in `assistant.activity`).
    pub tool_calls: usize,
}

const SYSTEM_PROMPT: &str = "You are the assistant inside FlowGo, a flow cytometry analysis app that works like FlowJo. \
You work on the workspace the person has open, only through FlowGo's tools (in an agent they may be named with a flowgo prefix). \
Before a whole job, such as unmixing or gating a plate, read its skill with read_skill and follow it step by step. \
Get sample ids from list_samples and parameter positions from sample_parameters before you gate or compute. \
Never invent numbers: get them with compute_stats or preview_table. \
Every edit you make shows on screen and is in the undo history. \
When a tool answers that a step is held back, ask the person and call it again with confirmed: true only after they say yes. \
Keep answers short and say what you changed.";

/// `assistant.chat`: sends the conversation to the endpoint and answers.
pub fn chat(session: &Session, args: ChatArgs) -> Result<ChatReply, AppError> {
    let settings = session.assistant.settings();
    if args.messages.is_empty() {
        return Err(AppError::invalid("There is nothing to answer yet."));
    }
    let url = client::Url::parse(&format!("{}/chat/completions", settings.chat_url))?;
    let timeout = Duration::from_secs(settings.timeout_secs);
    let mut messages = vec![json!({ "role": "system", "content": SYSTEM_PROMPT })];
    messages.extend(
        args.messages
            .iter()
            .map(|m| json!({ "role": m.role, "content": m.content })),
    );
    let direct = settings.mode == ChatMode::Direct;
    let mut calls = 0;
    for _ in 0..MAX_ROUNDS {
        let mut body = json!({ "model": settings.model, "messages": messages, "stream": false });
        if direct {
            body["tools"] = tools::openai_list();
        }
        let reply = client::post_json(&url, &settings.api_key, &body, timeout)?;
        let message = reply.pointer("/choices/0/message").cloned().ok_or_else(|| {
            AppError::new(
                "assistant",
                format!("The model's answer has no message: {}", short(&reply)),
            )
        })?;
        let tool_calls = message
            .get("tool_calls")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !direct || tool_calls.is_empty() {
            let content = message
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            return Ok(ChatReply {
                content: strip_thinking(&content),
                tool_calls: calls,
            });
        }
        messages.push(message);
        for call in tool_calls {
            let name = call
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let arguments = match call.pointer("/function/arguments") {
                Some(Value::String(text)) => serde_json::from_str(text).unwrap_or(Value::Null),
                Some(other) => other.clone(),
                None => Value::Null,
            };
            let outcome = call_tool(session, "panel", name, arguments);
            calls += 1;
            messages.push(json!({
                "role": "tool",
                "tool_call_id": call.get("id").cloned().unwrap_or(Value::Null),
                "content": outcome.text,
            }));
        }
    }
    Err(AppError::new(
        "assistant",
        format!(
            "The assistant took more than {MAX_ROUNDS} rounds of tool calls and was stopped. What it did so far is in the undo history."
        ),
    ))
}

fn short(value: &Value) -> String {
    value.to_string().chars().take(300).collect()
}

/// Qwen and other reasoning models may put their thinking before the
/// answer in `<think>` tags, which the panel does not show.
fn strip_thinking(text: &str) -> String {
    match text.find("</think>") {
        Some(end) if text.trim_start().starts_with("<think>") => {
            text[end + "</think>".len()..].trim().to_string()
        }
        _ => text.to_string(),
    }
}
