//! FlowGo's plugin interface.
//!
//! A plugin is a folder with a `plugin.json` manifest and a program: a
//! Python script, an R script or any executable. FlowGo hands it a
//! population's events as a CSV file, runs it in its own process, and reads
//! back one value per event for each output the manifest declares. Those
//! values become new parameters of the sample, which plot and gate like any
//! other (in the app: `crates/flowgo-app/src/embed.rs`).
//!
//! A plugin cannot take FlowGo down with it. It runs in a separate process
//! with its own memory; a crash, a non-zero exit, a timeout or a malformed
//! result is reported as an [`PluginError`] and FlowGo carries on. A run can
//! be stopped at any time, which kills the process.
//!
//! # The protocol
//!
//! FlowGo makes a fresh work folder for each run and writes into it:
//!
//! * `input.csv`: a header of the input parameter names, then one row per
//!   event, values as plain decimal numbers.
//! * `request.json`: the [`Request`] (plugin, inputs, seed, options and the
//!   paths below).
//! * the bridge libraries `flowgo_plugin.py` and `flowgo_plugin.R`.
//!
//! The process starts in the plugin's own folder with these environment
//! variables: `FLOWGO_REQUEST`, `FLOWGO_INPUT`, `FLOWGO_OUTPUT`,
//! `FLOWGO_WORK`, `FLOWGO_SEED`, `FLOWGO_BRIDGE_R`, `FLOWGO_OPTION_<NAME>`
//! for each option, and `PYTHONPATH` with the work folder first. It writes
//! `output.csv`: a header naming every declared output (any order, extra
//! columns are ignored), then one row per input row. `NaN`, `NA` or an
//! empty cell means no value. A line `progress STEP OF` on standard output
//! is shown as the run's progress. The last 4 KB of standard error is shown
//! when the run fails.
//!
//! The same events and seed should give the same results: FlowGo computes a
//! run again from its settings when its values have left the event cache.
//!
//! # Runtimes
//!
//! `"runtime": "python"` runs the entry script with Python 3: the program in
//! `FLOWGO_PYTHON` if set, else `py -3`, `python` or `python3` on Windows and
//! `python3` or `python` elsewhere. `"runtime": "r"` runs it with
//! `FLOWGO_RSCRIPT`, else `Rscript` on the path, else the newest
//! `C:\Program Files\R\R-*\bin\Rscript.exe` on Windows. `"runtime":
//! "command"` runs the entry itself, a path relative to the plugin folder.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The manifest's file name in a plugin folder.
pub const MANIFEST: &str = "plugin.json";
/// The Python bridge, as written to every work folder.
pub const BRIDGE_PYTHON: &str = include_str!("../bridge/flowgo_plugin.py");
/// The R bridge, as written to every work folder.
pub const BRIDGE_R: &str = include_str!("../bridge/flowgo_plugin.R");

/// The most outputs a plugin may declare.
pub const MAX_OUTPUTS: usize = 64;
/// The most options a plugin may declare.
pub const MAX_OPTIONS: usize = 64;
/// How long a run may take when the manifest does not say: one hour.
pub const DEFAULT_TIMEOUT: u64 = 3600;
/// The most standard error kept for the message of a failed run.
const STDERR_TAIL: usize = 4096;

/// What went wrong with a plugin.
#[derive(Debug)]
pub enum PluginError {
    /// The manifest is missing or wrong.
    Manifest(String),
    /// The settings of a run do not fit the plugin.
    Invalid(String),
    /// Python, R or the program could not be found or started.
    Start(String),
    /// The plugin failed: it crashed, exited with an error or timed out.
    Failed(String),
    /// Its output could not be read.
    Output(String),
    /// The run was stopped.
    Cancelled,
    /// Reading or writing the work folder failed.
    Io(io::Error),
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PluginError::Manifest(m)
            | PluginError::Invalid(m)
            | PluginError::Start(m)
            | PluginError::Failed(m)
            | PluginError::Output(m) => f.write_str(m),
            PluginError::Cancelled => f.write_str("the run was stopped"),
            PluginError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PluginError {}

impl From<io::Error> for PluginError {
    fn from(e: io::Error) -> PluginError {
        PluginError::Io(e)
    }
}

/// How a plugin's program is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    /// A Python 3 script.
    Python,
    /// An R script, run with Rscript.
    R,
    /// An executable.
    Command,
}

/// The values a plugin is given.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Values {
    /// Compensated values on the linear scale of the file, as FlowJo hands
    /// its plugins their data. The default.
    #[default]
    Linear,
    /// Each value's position on its axis's scale, from 0 to 1, as t-SNE and
    /// UMAP read them.
    Scaled,
}

/// What an output holds, for its default axis.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    /// Any number.
    #[default]
    Continuous,
    /// A cluster or class number, 1, 2, 3 and so on.
    Cluster,
}

/// One parameter a plugin makes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    /// Its name, in the output file and, with a suffix when taken, on the
    /// sample.
    pub name: String,
    /// What it holds.
    #[serde(default)]
    pub kind: OutputKind,
}

/// A setting the person picks before a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionSpec {
    /// Its name, as the plugin reads it.
    pub name: String,
    /// What the dialog calls it. Default: the name.
    #[serde(default)]
    pub label: Option<String>,
    /// Its value when the person leaves it.
    #[serde(default)]
    pub default: String,
    /// The values it may take, for a list; empty for free text.
    #[serde(default)]
    pub choices: Vec<String>,
}

/// A plugin's `plugin.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// What menus show.
    pub name: String,
    /// Its version, shown with each run.
    #[serde(default)]
    pub version: String,
    /// One or two sentences on what it does.
    #[serde(default)]
    pub description: String,
    /// How it starts.
    pub runtime: Runtime,
    /// The script or program, relative to the plugin folder.
    pub entry: String,
    /// Arguments after the entry.
    #[serde(default)]
    pub args: Vec<String>,
    /// The values it is given.
    #[serde(default)]
    pub values: Values,
    /// The parameters it makes.
    pub outputs: Vec<Output>,
    /// Its settings.
    #[serde(default)]
    pub options: Vec<OptionSpec>,
    /// The fewest input parameters. Default 1.
    #[serde(default = "one")]
    pub min_inputs: usize,
    /// The most input parameters. Default 200.
    #[serde(default = "two_hundred")]
    pub max_inputs: usize,
    /// Events given by default; more are downsampled. None: every event.
    #[serde(default)]
    pub default_events: Option<u64>,
    /// Seconds a run may take. Default one hour.
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

fn one() -> usize {
    1
}
fn two_hundred() -> usize {
    200
}

impl Manifest {
    /// Reads and checks `plugin.json` in `folder`.
    pub fn read(folder: &Path) -> Result<Manifest, PluginError> {
        let path = folder.join(MANIFEST);
        let bytes = fs::read(&path)
            .map_err(|e| PluginError::Manifest(format!("{} cannot be read: {e}", path.display())))?;
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| {
            PluginError::Manifest(format!("{} is not a plugin manifest: {e}", path.display()))
        })?;
        manifest.check()?;
        Ok(manifest)
    }

    /// Checks the manifest's own rules.
    pub fn check(&self) -> Result<(), PluginError> {
        let bad = |m: &str| Err(PluginError::Manifest(format!("Plugin \"{}\": {m}", self.name)));
        if self.name.trim().is_empty() {
            return Err(PluginError::Manifest("A plugin needs a name.".into()));
        }
        if self.entry.trim().is_empty() {
            return bad("it names no entry program");
        }
        if self.outputs.is_empty() || self.outputs.len() > MAX_OUTPUTS {
            return bad(&format!("it must declare 1 to {MAX_OUTPUTS} outputs"));
        }
        let mut seen = Vec::new();
        for output in &self.outputs {
            if !valid_name(&output.name) {
                return bad(&format!("output name \"{}\" is not allowed", output.name));
            }
            if seen.contains(&&output.name) {
                return bad(&format!("output \"{}\" is declared twice", output.name));
            }
            seen.push(&output.name);
        }
        if self.options.len() > MAX_OPTIONS {
            return bad(&format!("it may declare at most {MAX_OPTIONS} options"));
        }
        let mut seen = Vec::new();
        for option in &self.options {
            if !valid_name(&option.name) {
                return bad(&format!("option name \"{}\" is not allowed", option.name));
            }
            if seen.contains(&&option.name) {
                return bad(&format!("option \"{}\" is declared twice", option.name));
            }
            seen.push(&option.name);
            if !option.choices.is_empty() && !option.choices.contains(&option.default) {
                return bad(&format!(
                    "option \"{}\" defaults to a value not in its list",
                    option.name
                ));
            }
        }
        if self.min_inputs == 0 || self.min_inputs > self.max_inputs {
            return bad("its input counts are out of order");
        }
        if self.default_events == Some(0) || self.timeout_seconds == Some(0) {
            return bad("its event limit and timeout must be above zero");
        }
        Ok(())
    }

    /// The options of a run: the person's values over the defaults. A value
    /// for an option the plugin does not have, or outside its list, is an
    /// error.
    pub fn resolve_options(
        &self,
        given: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, PluginError> {
        for name in given.keys() {
            if !self.options.iter().any(|o| &o.name == name) {
                return Err(PluginError::Invalid(format!(
                    "The plugin \"{}\" has no option \"{name}\".",
                    self.name
                )));
            }
        }
        let mut options = BTreeMap::new();
        for option in &self.options {
            let value = given.get(&option.name).unwrap_or(&option.default);
            if !option.choices.is_empty() && !option.choices.contains(value) {
                return Err(PluginError::Invalid(format!(
                    "\"{value}\" is not one of the choices for {}.",
                    option.label.as_deref().unwrap_or(&option.name)
                )));
            }
            if value.len() > 4096 || value.contains('\0') {
                return Err(PluginError::Invalid(format!(
                    "The value for {} is too long or holds a null character.",
                    option.name
                )));
            }
            options.insert(option.name.clone(), value.clone());
        }
        Ok(options)
    }
}

/// A name usable as a parameter, option or environment variable: 1 to 64
/// characters, no commas, quotes, line breaks or control characters.
fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 64
        && name == name.trim()
        && !name.chars().any(|c| c.is_control() || matches!(c, ',' | '"'))
}

/// A plugin found on disk.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Installed {
    /// Its id: the folder's name.
    pub id: String,
    /// The folder.
    pub folder: PathBuf,
    /// Its manifest.
    pub manifest: Manifest,
}

/// A plugin folder that could not be loaded, and why.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Broken {
    /// The folder's name.
    pub id: String,
    /// Why it could not be loaded.
    pub problem: String,
}

/// Every plugin in `root`, one per folder, sorted by id, and the folders
/// whose manifests could not be read. A missing root holds none.
pub fn discover(root: &Path) -> (Vec<Installed>, Vec<Broken>) {
    let mut found = Vec::new();
    let mut broken = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return (found, broken);
    };
    for entry in entries.flatten() {
        let folder = entry.path();
        if !folder.is_dir() || !folder.join(MANIFEST).is_file() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        match Manifest::read(&folder) {
            Ok(manifest) => found.push(Installed { id, folder, manifest }),
            Err(e) => broken.push(Broken {
                id,
                problem: e.to_string(),
            }),
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    broken.sort_by(|a, b| a.id.cmp(&b.id));
    (found, broken)
}

/// Finds one plugin by id in `root`.
pub fn find(root: &Path, id: &str) -> Result<Installed, PluginError> {
    if id.is_empty() || id.contains(['/', '\\']) || id == "." || id == ".." {
        return Err(PluginError::Invalid(format!("\"{id}\" is not a plugin id.")));
    }
    let folder = root.join(id);
    if !folder.join(MANIFEST).is_file() {
        return Err(PluginError::Invalid(format!(
            "The plugin \"{id}\" is not installed in {}.",
            root.display()
        )));
    }
    let manifest = Manifest::read(&folder)?;
    Ok(Installed {
        id: id.to_owned(),
        folder,
        manifest,
    })
}

/// What a run is told, as `request.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// The plugin's id.
    pub plugin: String,
    /// The input parameter names, in the input file's order.
    pub inputs: Vec<String>,
    /// Events in the input file.
    pub events: u64,
    /// The seed of every random choice.
    pub seed: u64,
    /// The options, every one the plugin declares.
    pub options: BTreeMap<String, String>,
    /// The outputs wanted, by name.
    pub outputs: Vec<String>,
    /// The values' kind.
    pub values: Values,
    /// The input file.
    pub input: PathBuf,
    /// The output file to write.
    pub output: PathBuf,
}

/// How a run reports progress and is stopped.
pub struct Control<'a> {
    /// Set to stop the run; the process is killed.
    pub cancel: &'a AtomicBool,
    /// Called with each `progress STEP OF` line the plugin prints.
    pub progress: &'a (dyn Fn(u64, u64) + Sync),
}

impl fmt::Debug for Control<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Control")
            .field("cancel", &self.cancel)
            .finish_non_exhaustive()
    }
}

impl Control<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// What a run gave back.
#[derive(Debug, Clone, PartialEq)]
pub struct Results {
    /// One column per declared output, in the manifest's order, one value
    /// per input row.
    pub outputs: Vec<Vec<f32>>,
    /// How long it took.
    pub elapsed: Duration,
}

/// The input of a run: rows of values, row-major.
#[derive(Debug, Clone, Copy)]
pub struct Input<'a> {
    /// The parameter names.
    pub names: &'a [String],
    /// `names.len()` values per event.
    pub values: &'a [f32],
}

impl Input<'_> {
    fn rows(&self) -> usize {
        if self.names.is_empty() {
            0
        } else {
            self.values.len() / self.names.len()
        }
    }
}

/// Runs `plugin` on `input` in a new folder under `work_root`, removed
/// afterwards. Blocks until it ends, fails, times out or is stopped.
pub fn run(
    plugin: &Installed,
    input: Input<'_>,
    options: &BTreeMap<String, String>,
    seed: u64,
    work_root: &Path,
    control: &Control<'_>,
) -> Result<Results, PluginError> {
    let started = Instant::now();
    let manifest = &plugin.manifest;
    let dims = input.names.len();
    if dims < manifest.min_inputs || dims > manifest.max_inputs {
        return Err(PluginError::Invalid(format!(
            "{} takes {} to {} parameters.",
            manifest.name, manifest.min_inputs, manifest.max_inputs
        )));
    }
    if input.values.len() != dims * input.rows() {
        return Err(PluginError::Invalid("The input rows are not whole.".into()));
    }
    if let Some(bad) = input.names.iter().find(|n| !valid_name(n)) {
        return Err(PluginError::Invalid(format!(
            "The parameter name \"{bad}\" cannot be given to a plugin."
        )));
    }
    let options = manifest.resolve_options(options)?;
    let work = WorkDir::new(work_root)?;
    let input_path = work.path.join("input.csv");
    let output_path = work.path.join("output.csv");
    let request_path = work.path.join("request.json");
    write_input(&input_path, input, control)?;
    let request = Request {
        plugin: plugin.id.clone(),
        inputs: input.names.to_vec(),
        events: input.rows() as u64,
        seed,
        options: options.clone(),
        outputs: manifest.outputs.iter().map(|o| o.name.clone()).collect(),
        values: manifest.values,
        input: input_path.clone(),
        output: output_path.clone(),
    };
    fs::write(
        &request_path,
        serde_json::to_vec_pretty(&request).map_err(io::Error::other)?,
    )?;
    fs::write(work.path.join("flowgo_plugin.py"), BRIDGE_PYTHON)?;
    fs::write(work.path.join("flowgo_plugin.R"), BRIDGE_R)?;

    let mut command = command_for(plugin)?;
    command
        .current_dir(&plugin.folder)
        .env("FLOWGO_REQUEST", &request_path)
        .env("FLOWGO_INPUT", &input_path)
        .env("FLOWGO_OUTPUT", &output_path)
        .env("FLOWGO_WORK", &work.path)
        .env("FLOWGO_SEED", seed.to_string())
        .env("FLOWGO_BRIDGE_R", work.path.join("flowgo_plugin.R"))
        .env("PYTHONPATH", python_path(&work.path))
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in &options {
        command.env(format!("FLOWGO_OPTION_{}", env_name(name)), value);
    }
    let child = command.spawn().map_err(|e| {
        PluginError::Start(format!(
            "{} could not be started ({}): {e}",
            manifest.name,
            describe(&command)
        ))
    })?;
    let timeout = Duration::from_secs(manifest.timeout_seconds.unwrap_or(DEFAULT_TIMEOUT));
    let stderr = wait(child, control, timeout, &manifest.name)?;
    let outputs = read_output(&output_path, manifest, input.rows()).map_err(|e| match e {
        PluginError::Output(m) if !stderr.trim().is_empty() => {
            PluginError::Output(format!("{m}. It said: {}", stderr.trim()))
        }
        other => other,
    })?;
    Ok(Results {
        outputs,
        elapsed: started.elapsed(),
    })
}

/// A work folder, removed when dropped.
struct WorkDir {
    path: PathBuf,
}

impl WorkDir {
    fn new(root: &Path) -> io::Result<WorkDir> {
        fs::create_dir_all(root)?;
        let base = format!(
            "run-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        for attempt in 0..100 {
            let path = root.join(format!("{base}-{attempt}"));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(WorkDir { path }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("no free work folder name"))
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_input(path: &Path, input: Input<'_>, control: &Control<'_>) -> Result<(), PluginError> {
    let mut out = BufWriter::with_capacity(1 << 20, fs::File::create(path)?);
    writeln!(out, "{}", input.names.join(","))?;
    let dims = input.names.len();
    if dims > 0 {
        for (row, values) in input.values.chunks_exact(dims).enumerate() {
            if row % 65_536 == 0 && control.cancelled() {
                return Err(PluginError::Cancelled);
            }
            for (at, value) in values.iter().enumerate() {
                if at > 0 {
                    out.write_all(b",")?;
                }
                if value.is_finite() {
                    write!(out, "{value}")?;
                } else {
                    out.write_all(b"NaN")?;
                }
            }
            out.write_all(b"\n")?;
        }
    }
    out.flush()?;
    Ok(())
}

fn env_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

fn python_path(work: &Path) -> std::ffi::OsString {
    let mut paths = vec![work.to_path_buf()];
    if let Some(existing) = std::env::var_os("PYTHONPATH") {
        paths.extend(std::env::split_paths(&existing));
    }
    std::env::join_paths(paths).unwrap_or_else(|_| work.as_os_str().to_owned())
}

fn describe(command: &Command) -> String {
    let mut text = command.get_program().to_string_lossy().into_owned();
    for arg in command.get_args() {
        text.push(' ');
        text.push_str(&arg.to_string_lossy());
    }
    text
}

/// The command that starts a plugin, without its environment.
fn command_for(plugin: &Installed) -> Result<Command, PluginError> {
    let manifest = &plugin.manifest;
    let entry = plugin.folder.join(&manifest.entry);
    if !entry.is_file() {
        return Err(PluginError::Start(format!(
            "{}: its entry {} is missing.",
            manifest.name,
            entry.display()
        )));
    }
    let mut command = match manifest.runtime {
        Runtime::Command => Command::new(&entry),
        Runtime::Python => {
            let (program, first) = python()?;
            let mut command = Command::new(program);
            command.args(first);
            command.arg(&entry);
            command
        }
        Runtime::R => {
            let mut command = Command::new(rscript()?);
            command.arg("--vanilla").arg(&entry);
            command
        }
    };
    command.args(&manifest.args);
    Ok(command)
}

/// Whether `program` with `args` starts and exits cleanly.
fn answers(program: &Path, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Python 3: its program and the arguments before the script.
fn python() -> Result<(PathBuf, Vec<String>), PluginError> {
    if let Some(program) = std::env::var_os("FLOWGO_PYTHON") {
        return Ok((PathBuf::from(program), Vec::new()));
    }
    let candidates: &[(&str, &[&str])] = if cfg!(windows) {
        &[("py", &["-3"]), ("python", &[]), ("python3", &[])]
    } else {
        &[("python3", &[]), ("python", &[])]
    };
    for (program, first) in candidates {
        let mut check: Vec<&str> = first.to_vec();
        check.extend(["-c", "import sys; sys.exit(0 if sys.version_info[0] == 3 else 1)"]);
        if answers(Path::new(program), &check) {
            return Ok((
                PathBuf::from(program),
                first.iter().map(|s| (*s).to_owned()).collect(),
            ));
        }
    }
    Err(PluginError::Start(
        "Python 3 was not found. Install it from python.org, or set FLOWGO_PYTHON to its program.".into(),
    ))
}

/// Rscript's program.
fn rscript() -> Result<PathBuf, PluginError> {
    if let Some(program) = std::env::var_os("FLOWGO_RSCRIPT") {
        return Ok(PathBuf::from(program));
    }
    if answers(Path::new("Rscript"), &["--version"]) {
        return Ok(PathBuf::from("Rscript"));
    }
    if cfg!(windows) {
        for root in ["C:\\Program Files\\R", "C:\\Program Files (x86)\\R"] {
            let Ok(entries) = fs::read_dir(root) else { continue };
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path().join("bin").join("Rscript.exe"))
                .filter(|p| p.is_file())
                .collect();
            found.sort();
            if let Some(newest) = found.pop() {
                return Ok(newest);
            }
        }
    }
    Err(PluginError::Start(
        "R was not found. Install it from r-project.org, or set FLOWGO_RSCRIPT to Rscript's program.".into(),
    ))
}

/// Waits for the process, passing on its progress, and gives back the end
/// of its standard error. Kills it when stopped or out of time.
fn wait(
    mut child: Child,
    control: &Control<'_>,
    timeout: Duration,
    name: &str,
) -> Result<String, PluginError> {
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let tail = Arc::new(Mutex::new(Vec::<u8>::new()));
    let progress = thread::scope(|scope| {
        if let Some(stdout) = stdout {
            scope.spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    let mut words = line.split_whitespace();
                    if words.next() == Some("progress")
                        && let (Some(Ok(step)), Some(Ok(of))) =
                            (words.next().map(str::parse), words.next().map(str::parse))
                    {
                        (control.progress)(step, of);
                    }
                }
            });
        }
        if let Some(mut stderr) = stderr {
            let tail = Arc::clone(&tail);
            scope.spawn(move || {
                let mut buffer = [0_u8; 8192];
                while let Ok(n) = stderr.read(&mut buffer) {
                    if n == 0 {
                        break;
                    }
                    let mut tail = tail.lock().unwrap_or_else(PoisonError::into_inner);
                    tail.extend_from_slice(&buffer[..n]);
                    if tail.len() > STDERR_TAIL {
                        let cut = tail.len() - STDERR_TAIL;
                        tail.drain(..cut);
                    }
                }
            });
        }
        let started = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(Some(status));
            }
            if control.cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(None);
            }
            if started.elapsed() > timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(PluginError::Failed(format!(
                    "{name} took longer than {} seconds and was stopped",
                    timeout.as_secs()
                )));
            }
            thread::sleep(Duration::from_millis(20));
        }
    });
    let tail = String::from_utf8_lossy(&tail.lock().unwrap_or_else(PoisonError::into_inner)).into_owned();
    match progress {
        Ok(Some(status)) if status.success() => Ok(tail),
        Ok(Some(status)) => {
            let how = match status.code() {
                Some(code) => format!("exited with code {code}"),
                None => "crashed".to_owned(),
            };
            let said = tail.trim();
            Err(PluginError::Failed(if said.is_empty() {
                format!("{name} {how}")
            } else {
                format!("{name} {how}: {said}")
            }))
        }
        Ok(None) => Err(PluginError::Cancelled),
        Err(PluginError::Io(e)) => Err(PluginError::Failed(format!("{name} could not be watched: {e}"))),
        Err(e) => Err(e),
    }
}

/// One value of the output file.
fn parse_value(text: &str) -> Option<f32> {
    let text = text.trim().trim_matches('"');
    if text.is_empty()
        || text.eq_ignore_ascii_case("nan")
        || text.eq_ignore_ascii_case("na")
        || text.eq_ignore_ascii_case("null")
    {
        return Some(f32::NAN);
    }
    if text.eq_ignore_ascii_case("true") {
        return Some(1.0);
    }
    if text.eq_ignore_ascii_case("false") {
        return Some(0.0);
    }
    text.parse::<f64>().ok().map(|v| v as f32)
}

/// Reads `output.csv`: the declared outputs, `rows` values each.
fn read_output(path: &Path, manifest: &Manifest, rows: usize) -> Result<Vec<Vec<f32>>, PluginError> {
    let name = &manifest.name;
    let file = fs::File::open(path)
        .map_err(|_| PluginError::Output(format!("{name} finished without writing its results")))?;
    let mut lines = BufReader::with_capacity(1 << 20, file).lines();
    let header = match lines.next() {
        Some(line) => line?,
        None => return Err(PluginError::Output(format!("{name} wrote an empty results file"))),
    };
    let header: Vec<String> = header
        .trim_start_matches('\u{feff}')
        .split(',')
        .map(|h| h.trim().trim_matches('"').to_owned())
        .collect();
    let mut columns = Vec::with_capacity(manifest.outputs.len());
    for output in &manifest.outputs {
        let at = header
            .iter()
            .position(|h| *h == output.name)
            .ok_or_else(|| PluginError::Output(format!("{name} left out its output \"{}\"", output.name)))?;
        columns.push(at);
    }
    let mut outputs = vec![Vec::with_capacity(rows); columns.len()];
    let mut row = 0_usize;
    for line in lines {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        row += 1;
        if row > rows {
            return Err(PluginError::Output(format!(
                "{name} wrote more rows than the {rows} events it was given"
            )));
        }
        let cells: Vec<&str> = line.split(',').collect();
        for (output, at) in outputs.iter_mut().zip(&columns) {
            let value = cells.get(*at).and_then(|c| parse_value(c)).ok_or_else(|| {
                PluginError::Output(format!("{name} wrote a value FlowGo cannot read in row {row}"))
            })?;
            output.push(value);
        }
    }
    if row != rows {
        return Err(PluginError::Output(format!(
            "{name} wrote {row} rows for the {rows} events it was given"
        )));
    }
    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(json: &str) -> Result<Manifest, PluginError> {
        let manifest: Manifest =
            serde_json::from_str(json).map_err(|e| PluginError::Manifest(e.to_string()))?;
        manifest.check()?;
        Ok(manifest)
    }

    #[test]
    fn manifests_are_checked() {
        let good = manifest(
            r#"{"name":"K","runtime":"python","entry":"k.py","outputs":[{"name":"Cluster","kind":"cluster"}],
                "options":[{"name":"k","default":"10"},{"name":"mode","default":"a","choices":["a","b"]}]}"#,
        );
        let good = good.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(good.values, Values::Linear);
        assert_eq!((good.min_inputs, good.max_inputs), (1, 200));
        for bad in [
            r#"{"name":"K","runtime":"python","entry":"k.py","outputs":[]}"#,
            r#"{"name":"K","runtime":"python","entry":"k.py","outputs":[{"name":"a,b"}]}"#,
            r#"{"name":"K","runtime":"python","entry":"k.py","outputs":[{"name":"A"},{"name":"A"}]}"#,
            r#"{"name":"K","runtime":"python","entry":"","outputs":[{"name":"A"}]}"#,
            r#"{"name":"K","runtime":"python","entry":"k.py","outputs":[{"name":"A"}],"min_inputs":3,"max_inputs":2}"#,
            r#"{"name":"K","runtime":"python","entry":"k.py","outputs":[{"name":"A"}],
                "options":[{"name":"m","default":"c","choices":["a","b"]}]}"#,
            r#"{"name":"K","runtime":"java","entry":"k.py","outputs":[{"name":"A"}]}"#,
            r#"{"name":"K","runtime":"python","entry":"k.py","outputs":[{"name":"A"}],"surprise":1}"#,
        ] {
            assert!(manifest(bad).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn options_take_defaults_and_refuse_strangers() {
        let m = manifest(
            r#"{"name":"K","runtime":"r","entry":"k.R","outputs":[{"name":"C"}],
                "options":[{"name":"k","default":"10"},{"name":"mode","default":"a","choices":["a","b"]}]}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let mut given = BTreeMap::new();
        given.insert("mode".to_owned(), "b".to_owned());
        let options = m.resolve_options(&given).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(options.get("k").map(String::as_str), Some("10"));
        assert_eq!(options.get("mode").map(String::as_str), Some("b"));
        given.insert("mode".to_owned(), "c".to_owned());
        assert!(m.resolve_options(&given).is_err());
        let mut stranger = BTreeMap::new();
        stranger.insert("z".to_owned(), "1".to_owned());
        assert!(m.resolve_options(&stranger).is_err());
    }

    #[test]
    fn values_parse_as_plugins_write_them() {
        assert_eq!(parse_value(" 2.5 "), Some(2.5));
        assert_eq!(parse_value("\"3\""), Some(3.0));
        assert_eq!(parse_value("1e3"), Some(1000.0));
        assert_eq!(parse_value("TRUE"), Some(1.0));
        for none in ["", "NA", "nan", "NaN", "null"] {
            assert!(parse_value(none).is_some_and(f32::is_nan), "{none}");
        }
        assert_eq!(parse_value("abc"), None);
        assert_eq!(env_name("min dist"), "MIN_DIST");
    }

    #[test]
    fn ids_cannot_leave_the_plugin_folder() {
        let root = Path::new("plugins");
        for id in ["", "..", "a/b", "a\\b"] {
            assert!(find(root, id).is_err(), "{id}");
        }
    }
}
