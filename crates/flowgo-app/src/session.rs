//! One running FlowGo: the open workspace, the event cache and the memory
//! budget.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flowgo_analysis::{Batch, Evaluations, Model};
use flowgo_cache::{BudgetStats, CacheConfig, EventCache, MemoryBudget};
use flowgo_gate::Scale;
use flowgo_journal::{Command, Effect, Job, JournalError, Step, WorkspaceFile};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, file_name};
use crate::gating::ScaleSpec;
use crate::groups::{GROUP_KIND, JoinLiveGroups};
use crate::layout::LAYOUT_KIND;
use crate::page_data::LastPageSlot;
use crate::sample::{
    AddSamples, Inspected, PANEL_KIND, PanelRecord, RemoveSamples, SAMPLE_KIND, SampleRecord, expand, inspect,
};
use crate::template_layouts::{PlaceTemplateLayouts, TEMPLATE_LAYOUT_KIND};

/// The file extension of a FlowGo workspace, without the dot.
pub const WORKSPACE_EXTENSION: &str = "flowgo";

/// The most workspaces the list of recent ones holds.
const RECENT_LIMIT: usize = 12;

/// The most threads that open FCS files at once while samples are added.
const INSPECT_THREADS: usize = 8;

/// How long a new evaluation of a sample's gates waits for memory that
/// other work is using.
const EVALUATION_WAIT: Duration = Duration::from_secs(10);

/// Where a session keeps its files and how much memory it may use.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// A folder for small settings files, such as the list of recent
    /// workspaces. Created when missing.
    pub data_dir: PathBuf,
    /// The folder of the event cache. Created when it is first needed.
    pub cache_dir: PathBuf,
    /// The memory budget of the engine in bytes. FlowGo's default is 2 GiB.
    pub memory_limit: u64,
    /// FlowGo's version, as shown and as written into reports. CI numbers
    /// each installer it builds, and only the shell knows that number.
    pub version: String,
}

impl SessionConfig {
    /// A configuration that keeps everything under one folder, with the
    /// default memory budget of 2 GiB.
    pub fn under(dir: impl AsRef<Path>) -> SessionConfig {
        let dir = dir.as_ref();
        SessionConfig {
            data_dir: dir.to_path_buf(),
            cache_dir: dir.join("cache"),
            memory_limit: 2 << 30,
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }
}

/// What the interface shows about the open workspace, outside the sample
/// list. Small, and sent back by every command that changes the workspace.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkspaceState {
    /// Whether a workspace is open. The other fields are empty when not.
    pub open: bool,
    /// The workspace file.
    pub path: Option<String>,
    /// The workspace's name: its file name without the extension.
    pub name: Option<String>,
    /// A number that goes up with every change to the workspace, by an
    /// edit, an undo or a redo.
    pub revision: u64,
    /// The number of samples.
    pub samples: u64,
    /// The number of events in all samples together.
    pub events: u64,
    /// The label of the step that undo would take back, when there is one.
    pub undo: Option<String>,
    /// The label of the step that redo would bring back, when there is one.
    pub redo: Option<String>,
}

/// One line of the sample list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SampleRow {
    /// The sample's id in the workspace.
    pub id: u64,
    /// The file's name.
    pub name: String,
    /// The file's full path.
    pub path: String,
    /// The number of events.
    pub events: u64,
    /// The file's size in bytes.
    pub bytes: u64,
    /// The well, when the file names one.
    pub well: Option<String>,
    /// The plate, when the file names one.
    pub plate: Option<String>,
    /// The cytometer, from `$CYT`.
    pub cytometer: Option<String>,
    /// The acquisition date as the file wrote it.
    pub date: Option<String>,
    /// The id of the sample's panel.
    pub panel: String,
    /// The number of parameters.
    pub parameters: usize,
    /// Whether the FCS file is no longer where the workspace recorded it.
    pub missing: bool,
    /// What the sample holds, by name, such as its cell line and stain: see
    /// [`SampleRecord::labels`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
}

impl SampleRow {
    /// What the sample holds under a name, in any case.
    pub fn label(&self, name: &str) -> Option<&str> {
        self.labels
            .iter()
            .find(|(key, _)| key.to_lowercase() == name.to_lowercase())
            .map(|(_, value)| value.as_str())
    }
}

/// A file that was not added, and why.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Skipped {
    /// The file or folder.
    pub path: String,
    /// The reason, as a sentence.
    pub reason: String,
}

/// What adding samples did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AddReport {
    /// The ids of the new samples, in the order they were added.
    pub added: Vec<u64>,
    /// The files that were left out.
    pub skipped: Vec<Skipped>,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// What an edit, an undo or a redo did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StepReport {
    /// Whether anything changed. Undo with nothing to undo changes nothing.
    pub done: bool,
    /// The label of the step, such as `Add 96 samples`.
    pub label: Option<String>,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// One entry of the workspace's history.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HistoryRow {
    /// The entry's number.
    pub seq: u64,
    /// The label of the step.
    pub label: String,
    /// When it was made, in milliseconds since 1970-01-01 UTC.
    pub at_unix_ms: i64,
    /// Whether the step is currently undone.
    pub undone: bool,
}

/// A workspace that was opened before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recent {
    /// The workspace file.
    pub path: String,
    /// The workspace's name.
    pub name: String,
    /// When it was last opened, in milliseconds since 1970-01-01 UTC.
    pub opened_unix_ms: u64,
    /// Whether the file is still there. Not stored.
    #[serde(default, skip_deserializing)]
    pub exists: bool,
}

/// The engine's memory use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MemoryReport {
    /// The budget in bytes.
    pub limit: u64,
    /// Bytes in use now.
    pub used: u64,
    /// The most bytes that were in use at once.
    pub peak: u64,
}

impl From<BudgetStats> for MemoryReport {
    fn from(stats: BudgetStats) -> MemoryReport {
        MemoryReport {
            limit: stats.limit,
            used: stats.used,
            peak: stats.peak,
        }
    }
}

/// What the interface asks for once, when it starts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppInfo {
    /// FlowGo's version.
    pub version: String,
    /// The extension of workspace files, without the dot.
    pub workspace_extension: &'static str,
    /// The extension of template files, without the dot.
    pub template_extension: &'static str,
    /// The folder of the event cache.
    pub cache_dir: String,
    /// The engine's memory use.
    pub memory: MemoryReport,
    /// The workspaces opened before, newest first.
    pub recent: Vec<Recent>,
    /// The open workspace, which is set at the start when FlowGo was
    /// started with a workspace file.
    pub state: WorkspaceState,
}

/// A sample's parameter list, plate and cytometer.
type PlateKey = (String, Option<String>, Option<String>);

fn plate_key(sample: &SampleRecord) -> PlateKey {
    (
        sample.panel.clone(),
        sample.plate().map(str::to_owned),
        sample.cytometer().map(str::to_owned),
    )
}

/// The open workspace file with the engine's copy of its samples, gates,
/// scales and matrices.
pub(crate) struct Open {
    /// Which opening this is: see [`Session::opening`].
    opening: u64,
    pub(crate) file: WorkspaceFile,
    pub(crate) samples: BTreeMap<u64, SampleRecord>,
    pub(crate) panels: HashMap<String, Arc<PanelRecord>>,
    pub(crate) model: Model,
    /// How many steps changed anything but layouts.
    data: u64,
    /// The samples of each plate: see [`Open::plate_of`].
    plates: OnceCell<HashMap<PlateKey, Vec<u64>>>,
}

impl Open {
    fn load(file: WorkspaceFile) -> Result<Open, AppError> {
        let model = Model::load(&file)?;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut open = Open {
            opening: NEXT.fetch_add(1, Ordering::Relaxed),
            file,
            samples: BTreeMap::new(),
            panels: HashMap::new(),
            model,
            data: 0,
            plates: OnceCell::new(),
        };
        open.reload()?;
        Ok(open)
    }

    /// Reads every sample and panel from the file again.
    fn reload(&mut self) -> Result<(), AppError> {
        let mut samples = BTreeMap::new();
        let mut panels = HashMap::new();
        let mut bad = None;
        self.file.for_each(SAMPLE_KIND, |id, bytes| {
            match (id.parse::<u64>(), serde_json::from_slice::<SampleRecord>(bytes)) {
                (Ok(id), Ok(record)) => {
                    samples.insert(id, record);
                }
                _ => bad = Some(format!("sample {id}")),
            }
        })?;
        self.file.for_each(PANEL_KIND, |id, bytes| {
            match serde_json::from_slice::<PanelRecord>(bytes) {
                Ok(record) => {
                    panels.insert(id.to_owned(), Arc::new(record));
                }
                Err(_) => bad = Some(format!("panel {id}")),
            }
        })?;
        if let Some(what) = bad {
            return Err(AppError::new(
                "damaged",
                format!(
                    "{} holds a {what} that this FlowGo cannot read.",
                    file_name(self.file.path())
                ),
            ));
        }
        self.data += 1;
        self.plates.take();
        self.samples = samples;
        self.panels = panels;
        self.model = Model::load(&self.file)?;
        Ok(())
    }

    /// Brings the engine's copy in line with the file after a step.
    fn follow(&mut self, step: &Step) -> Result<(), AppError> {
        if step.changes.iter().any(|change| change.kind != LAYOUT_KIND) {
            self.data += 1;
        }
        if step.changes.iter().any(|change| change.kind == SAMPLE_KIND) {
            self.plates.take();
        }
        for change in &step.changes {
            match change.kind.as_str() {
                SAMPLE_KIND => {
                    let Ok(id) = change.id.parse::<u64>() else {
                        continue;
                    };
                    match self.read::<SampleRecord>(SAMPLE_KIND, &change.id, change.effect)? {
                        Some(record) => self.samples.insert(id, record),
                        None => self.samples.remove(&id),
                    };
                }
                PANEL_KIND => {
                    match self.read::<PanelRecord>(PANEL_KIND, &change.id, change.effect)? {
                        Some(record) => self.panels.insert(change.id.clone(), Arc::new(record)),
                        None => self.panels.remove(&change.id),
                    };
                }
                // Gates, scales and matrices are the model's to follow.
                _ => {}
            }
        }
        self.model.apply(&self.file, step)?;
        Ok(())
    }

    /// Which opening this is and how often its data has changed. Steps on
    /// layouts alone do not count, since a layout holds no data.
    pub(crate) fn data_state(&self) -> (u64, u64) {
        (self.opening, self.data)
    }

    /// The samples of `record`'s plate that were recorded with the same
    /// parameters on the same cytometer, in the order of their ids. A large
    /// workspace is looked through once for all of them.
    pub(crate) fn plate_of(&self, record: &SampleRecord) -> impl Iterator<Item = &SampleRecord> {
        let plates = self.plates.get_or_init(|| {
            let mut plates: HashMap<PlateKey, Vec<u64>> = HashMap::new();
            for (id, sample) in &self.samples {
                plates.entry(plate_key(sample)).or_default().push(*id);
            }
            plates
        });
        plates
            .get(&plate_key(record))
            .into_iter()
            .flatten()
            .filter_map(|id| self.samples.get(id))
    }

    fn read<T: for<'de> Deserialize<'de>>(
        &self,
        kind: &str,
        id: &str,
        effect: Effect,
    ) -> Result<Option<T>, AppError> {
        if effect == Effect::Removed {
            return Ok(None);
        }
        match self.file.get(kind, id)? {
            Some(bytes) => Ok(Some(serde_json::from_slice(&bytes).map_err(|e| {
                AppError::new(
                    "damaged",
                    format!("The workspace's {kind} {id} cannot be read: {e}"),
                )
            })?)),
            None => Ok(None),
        }
    }

    pub(crate) fn state(&self) -> Result<WorkspaceState, AppError> {
        let path = self.file.path();
        Ok(WorkspaceState {
            open: true,
            path: Some(path.display().to_string()),
            name: Some(workspace_name(path)),
            revision: self.file.revision(),
            samples: self.samples.len() as u64,
            events: self.samples.values().map(|s| s.events).sum(),
            undo: self.file.next_undo()?.map(|entry| entry.label),
            redo: self.file.next_redo()?.map(|entry| entry.label),
        })
    }
}

fn closed_state() -> WorkspaceState {
    WorkspaceState {
        open: false,
        path: None,
        name: None,
        revision: 0,
        samples: 0,
        events: 0,
        undo: None,
        redo: None,
    }
}

/// A workspace's name: its file name without the extension.
fn workspace_name(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| file_name(path), |stem| stem.to_string_lossy().into_owned())
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

/// The files the axes of unmixed dyes were fitted to, and the matrix.
type UnmixedKey = (Vec<String>, String);

/// One running FlowGo. Every method can be called from any thread.
///
/// The session owns the memory budget, so everything that loads event data
/// goes through it and FlowGo's memory use stays under one limit.
pub struct Session {
    pub(crate) config: SessionConfig,
    budget: MemoryBudget,
    open: Mutex<Option<Open>>,
    /// The number and the path of the open workspace, for a look that does
    /// not wait for `open`. Written only while `open` is locked.
    now_open: Mutex<Option<(u64, String)>>,
    cache: Mutex<Option<EventCache>>,
    /// The latest evaluation of each sample's gates, by the sample's id.
    pub(crate) evaluations: Evaluations,
    /// The default scales built so far, by their settings. Building a
    /// biexponential scale fills a table, and a plate shares a few.
    pub(crate) default_scales: Mutex<HashMap<String, Scale>>,
    /// The default scatter axes fitted so far, by the files they were
    /// fitted to and the parameter's position.
    pub(crate) fitted_scales: Mutex<HashMap<(Vec<String>, usize), ScaleSpec>>,
    /// The default axes of unmixed dyes fitted so far, by the files they
    /// were fitted to and the matrix.
    pub(crate) unmixed_scales: Mutex<HashMap<UnmixedKey, Arc<[ScaleSpec]>>>,
    /// The data of the last page of a layout that was drawn.
    pub(crate) last_page: LastPageSlot,
    /// The t-SNE, UMAP or FlowSOM run in progress.
    pub(crate) jobs: crate::embed::Jobs,
    /// The open workspace's last qFACS run.
    pub(crate) last_qfacs: Mutex<Option<Arc<crate::qfacs::LastRun>>>,
    /// The assistant's own last qFACS run, apart from the one on the screen
    /// so that the screen's numbers keep their math.
    pub(crate) assistant_qfacs: Mutex<Option<Arc<crate::qfacs::LastRun>>>,
    /// The open workspace's last LEGENDplex run.
    pub(crate) last_legendplex: Mutex<Option<Arc<crate::legendplex::LastRun>>>,
    /// The assistant's settings, activity and tool server state.
    pub(crate) assistant: crate::assistant::AssistantState,
}

impl Session {
    /// Starts a session with nothing open. Nothing is created on disk until
    /// it is needed.
    pub fn new(config: SessionConfig) -> Session {
        let budget = MemoryBudget::new(config.memory_limit);
        let evaluations = Evaluations::new(&budget, EVALUATION_WAIT);
        let assistant = crate::assistant::AssistantState::load(&config.data_dir);
        Session {
            assistant,
            config,
            budget,
            open: Mutex::new(None),
            now_open: Mutex::new(None),
            cache: Mutex::new(None),
            evaluations,
            default_scales: Mutex::new(HashMap::new()),
            fitted_scales: Mutex::new(HashMap::new()),
            unmixed_scales: Mutex::new(HashMap::new()),
            last_page: LastPageSlot::default(),
            jobs: crate::embed::Jobs::default(),
            last_qfacs: Mutex::new(None),
            assistant_qfacs: Mutex::new(None),
            last_legendplex: Mutex::new(None),
        }
    }

    /// A panic while the lock is held leaves the engine's copy of the
    /// samples at worst behind the file, and never the file half written,
    /// so a poisoned lock is still safe to use.
    pub(crate) fn lock(&self) -> MutexGuard<'_, Option<Open>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The event cache, opened on first use.
    pub(crate) fn cache(&self) -> Result<EventCache, AppError> {
        let mut slot = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cache) = slot.as_ref() {
            return Ok(cache.clone());
        }
        let cache = EventCache::open(&self.config.cache_dir, CacheConfig::default(), &self.budget)?;
        *slot = Some(cache.clone());
        Ok(cache)
    }

    /// What the interface needs when it starts.
    pub fn info(&self) -> Result<AppInfo, AppError> {
        Ok(AppInfo {
            version: self.config.version.clone(),
            workspace_extension: WORKSPACE_EXTENSION,
            template_extension: crate::templates::TEMPLATE_EXTENSION,
            cache_dir: self.config.cache_dir.display().to_string(),
            memory: self.memory(),
            recent: self.recent(),
            state: self.state()?,
        })
    }

    /// The engine's memory use against its budget.
    pub fn memory(&self) -> MemoryReport {
        self.budget.stats().into()
    }

    /// The open workspace, or a state that says none is open.
    pub fn state(&self) -> Result<WorkspaceState, AppError> {
        match self.lock().as_ref() {
            Some(open) => open.state(),
            None => Ok(closed_state()),
        }
    }

    /// Creates a workspace file and opens it. A file that already exists is
    /// never replaced.
    pub fn create_workspace(&self, path: &Path) -> Result<WorkspaceState, AppError> {
        if path.exists() {
            return Err(AppError::new(
                "exists",
                format!(
                    "{} already exists. Open it, or choose another name. FlowGo does not replace a workspace.",
                    file_name(path)
                ),
            ));
        }
        self.open_file(path)
    }

    /// Opens an existing workspace file, closing the one that is open.
    pub fn open_workspace(&self, path: &Path) -> Result<WorkspaceState, AppError> {
        if !path.is_file() {
            return Err(AppError::not_found(format!("{} was not found.", path.display())));
        }
        self.open_file(path)
    }

    pub(crate) fn open_file(&self, path: &Path) -> Result<WorkspaceState, AppError> {
        // Opened before the current workspace is closed, so that a file that
        // cannot be opened leaves the current one in place.
        let already = self
            .lock()
            .as_ref()
            .is_some_and(|open| same_file(open.file.path(), path));
        if already {
            return self.state();
        }
        let open = Open::load(WorkspaceFile::open(path)?)?;
        let state = open.state()?;
        let previous = {
            let mut slot = self.lock();
            self.set_now_open(Some((open.opening, open.file.path().display().to_string())));
            slot.replace(open)
        };
        // Sample ids start again in every workspace.
        self.forget_results();
        if let Some(previous) = previous {
            // Every edit is already on disk; closing only folds the
            // write-ahead file in, which the next open would do as well.
            let _ = previous.file.close();
        }
        self.remember(path);
        Ok(state)
    }

    /// Notes which workspace is open. The command that opened it goes on
    /// in it.
    fn set_now_open(&self, now: Option<(u64, String)>) {
        MEANT.with(|meant| {
            if meant.get().is_some() {
                meant.set(Some(now.as_ref().map_or(0, |(opening, _)| *opening)));
            }
        });
        *self.now_open.lock().unwrap_or_else(PoisonError::into_inner) = now;
    }

    /// The number of the open workspace, 0 when none is open. Each opening
    /// has its own, also of the same file.
    pub(crate) fn opening(&self) -> u64 {
        self.now_open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, |(opening, _)| *opening)
    }

    /// The number of the workspace at `path`, written as in
    /// [`WorkspaceState::path`], or [`GONE`] when it is not the open one.
    pub(crate) fn opening_of(&self, path: &str) -> u64 {
        self.now_open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|(_, open)| open == path)
            .map_or(GONE, |(opening, _)| *opening)
    }

    /// Drops what was computed for the workspace that was open.
    fn forget_results(&self) {
        self.evaluations.clear();
        for run in [&self.last_qfacs, &self.assistant_qfacs] {
            *run.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
        *self
            .last_legendplex
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Closes the open workspace. Nothing needs saving: every edit was
    /// written when it was made.
    pub fn close_workspace(&self) -> Result<WorkspaceState, AppError> {
        let closed = {
            let mut slot = self.lock();
            self.set_now_open(None);
            slot.take()
        };
        if let Some(open) = closed {
            self.forget_results();
            open.file.close()?;
        }
        Ok(closed_state())
    }

    /// The sample list, in the order the samples were added.
    pub fn samples(&self) -> Result<Vec<SampleRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(open
            .samples
            .iter()
            .map(|(id, sample)| SampleRow {
                id: *id,
                name: sample.name.clone(),
                path: sample.path.clone(),
                events: sample.events,
                bytes: sample.bytes,
                well: sample.well().map(str::to_owned),
                plate: sample.plate().map(str::to_owned),
                cytometer: sample.cytometer().map(str::to_owned),
                date: sample.date().map(str::to_owned),
                panel: sample.panel.clone(),
                parameters: open.panels.get(&sample.panel).map_or(0, |p| p.parameters.len()),
                missing: !Path::new(&sample.path).is_file(),
                labels: sample.labels(),
            })
            .collect())
    }

    /// The parameter list stored under a panel id.
    pub fn panel(&self, id: &str) -> Result<Arc<PanelRecord>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        open.panels
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::not_found(format!("The workspace has no panel {id}.")))
    }

    /// Adds FCS files to the workspace as one step of undo. A folder stands
    /// for every `.fcs` file in it and below it.
    ///
    /// A file that cannot be read, or whose content is already in the
    /// workspace, is left out and reported, and the rest are added.
    pub fn add_samples(&self, paths: &[PathBuf]) -> Result<AddReport, AppError> {
        if self.lock().is_none() {
            return Err(AppError::no_workspace());
        }
        let (files, failed) = expand(paths);
        let mut skipped: Vec<Skipped> = failed
            .into_iter()
            .map(|(path, reason)| Skipped {
                path: path.display().to_string(),
                reason,
            })
            .collect();

        // The files are opened without the lock, so the interface can still
        // ask for the workspace's state while a large folder is read.
        let inspected = inspect_all(&files);

        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let mut known: HashSet<String> = open.samples.values().map(|s| s.source.clone()).collect();
        let mut items = Vec::new();
        for (path, result) in files.iter().zip(inspected) {
            match result {
                Ok(item) if known.insert(item.sample.source.clone()) => items.push(item),
                Ok(_) => skipped.push(Skipped {
                    path: path.display().to_string(),
                    reason: "It is already in the workspace.".into(),
                }),
                Err(e) => skipped.push(Skipped {
                    path: path.display().to_string(),
                    reason: e.message,
                }),
            }
        }

        let mut added = Vec::new();
        if !items.is_empty() {
            // With groups in the workspace, the new samples get the gates
            // of the live groups they fit in the same step of undo, and
            // a template's waiting layouts are placed on them.
            let step = if open.file.count(GROUP_KIND)? == 0 && open.file.count(TEMPLATE_LAYOUT_KIND)? == 0 {
                run(open, |file| file.execute(&AddSamples { items }))?
            } else {
                let sources = items.iter().map(|item| item.sample.source.clone()).collect();
                let add = AddSamples { items };
                let batch = Batch::new(
                    add.label(),
                    vec![
                        Box::new(add),
                        Box::new(JoinLiveGroups { sources }),
                        Box::new(PlaceTemplateLayouts),
                    ],
                );
                run(open, |file| file.execute(&batch))?
            };
            if let Some(step) = step {
                added = step
                    .changes
                    .iter()
                    .filter(|c| c.kind == SAMPLE_KIND && c.effect == Effect::Created)
                    .filter_map(|c| c.id.parse().ok())
                    .collect();
                added.sort_unstable();
            }
        }
        Ok(AddReport {
            added,
            skipped,
            state: open.state()?,
        })
    }

    /// Removes samples from the workspace as one step of undo. The FCS
    /// files are not touched. Ids that are not in the workspace are ignored.
    pub fn remove_samples(&self, ids: &[u64]) -> Result<StepReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let mut ids: Vec<u64> = ids
            .iter()
            .copied()
            .filter(|id| open.samples.contains_key(id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let single_name = match ids.as_slice() {
            [one] => open.samples.get(one).map(|s| s.name.clone()),
            _ => None,
        };
        let step = if ids.is_empty() {
            None
        } else {
            run(open, |file| file.execute(&RemoveSamples { ids, single_name }))?
        };
        report(open, step)
    }

    /// Takes back the last step. Does nothing when there is none.
    pub fn undo(&self) -> Result<StepReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let step = run(open, WorkspaceFile::undo)?;
        report(open, step)
    }

    /// Brings back the step that was last undone. Does nothing when there
    /// is none.
    pub fn redo(&self) -> Result<StepReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let step = run(open, WorkspaceFile::redo)?;
        report(open, step)
    }

    /// The newest entries of the workspace's history, newest first.
    pub fn history(&self, limit: usize) -> Result<Vec<HistoryRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        Ok(open
            .file
            .history(limit)?
            .into_iter()
            .map(|entry| HistoryRow {
                seq: entry.seq,
                label: entry.label,
                at_unix_ms: entry.at_unix_ms,
                undone: entry.undone,
            })
            .collect())
    }

    /// The workspaces opened before, newest first.
    pub fn recent(&self) -> Vec<Recent> {
        let mut list = self.read_recent();
        for entry in &mut list {
            entry.exists = Path::new(&entry.path).is_file();
        }
        list
    }

    fn recent_file(&self) -> PathBuf {
        self.config.data_dir.join("recent.json")
    }

    fn read_recent(&self) -> Vec<Recent> {
        fs::read(self.recent_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Puts a workspace at the top of the recent list. The list is a
    /// convenience, so a failure to write it is not reported.
    fn remember(&self, path: &Path) {
        let Some(text) = path.to_str() else { return };
        let mut list = self.read_recent();
        list.retain(|entry| !same_file(Path::new(&entry.path), path));
        list.insert(
            0,
            Recent {
                path: text.to_owned(),
                name: workspace_name(path),
                opened_unix_ms: now_unix_ms(),
                exists: true,
            },
        );
        list.truncate(RECENT_LIMIT);
        let Ok(bytes) = serde_json::to_vec_pretty(&list) else {
            return;
        };
        let target = self.recent_file();
        let temp = target.with_extension("json.tmp");
        // Written under another name and renamed, so a crash in the middle
        // leaves the old list.
        if fs::create_dir_all(&self.config.data_dir).is_ok() && fs::write(&temp, bytes).is_ok() {
            let _ = fs::rename(&temp, &target);
        }
    }

    /// Takes a workspace off the recent list, for one that no longer exists.
    pub fn forget_recent(&self, path: &Path) -> Vec<Recent> {
        let mut list = self.read_recent();
        list.retain(|entry| !same_file(Path::new(&entry.path), path));
        if let Ok(bytes) = serde_json::to_vec_pretty(&list) {
            let _ = fs::write(self.recent_file(), bytes);
        }
        self.recent()
    }
}

/// Whether two paths name the same file, as far as can be told without
/// opening it.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

thread_local! {
    /// The job the edits made on this thread belong to: see [`in_job`].
    static JOB: std::cell::RefCell<Option<Job>> = const { std::cell::RefCell::new(None) };
}

/// Runs `work` with every edit it makes on this thread counted as part of
/// `job`, so that one undo takes the job's edits back together. An
/// assistant's tool call runs through here while it has a job open; the
/// person's own edits, on other threads, never join it.
pub(crate) fn in_job<T>(job: Option<Job>, work: impl FnOnce() -> T) -> T {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            JOB.with(|slot| *slot.borrow_mut() = None);
        }
    }
    JOB.with(|slot| *slot.borrow_mut() = job);
    let _clear = Clear;
    work()
}

thread_local! {
    /// The workspace the command running on this thread is meant for: see
    /// [`in_workspace`].
    static MEANT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Stands for a workspace that is not open any more in [`in_workspace`].
pub(crate) const GONE: u64 = u64::MAX;

/// Runs `work` for the workspace with this number ([`Session::opening`]).
///
/// An assistant can open another workspace while the interface still shows
/// the one before, or while a long command runs. Sample ids start again in
/// every workspace, so what was meant for the one would land in the other.
/// While `work` runs, edits and reads of samples on this thread are refused
/// once another workspace is open.
pub(crate) fn in_workspace<T>(opening: u64, work: impl FnOnce() -> T) -> T {
    struct Back(Option<u64>);
    impl Drop for Back {
        fn drop(&mut self) {
            MEANT.with(|meant| meant.set(self.0));
        }
    }
    let _back = Back(MEANT.with(|meant| meant.replace(Some(opening))));
    work()
}

/// The workspace the command on this thread is meant for, to pass on to the
/// threads that work for it.
pub(crate) fn meant() -> Option<u64> {
    MEANT.with(std::cell::Cell::get)
}

/// Whether the command on this thread already knows its workspace.
pub(crate) fn has_workspace() -> bool {
    MEANT.with(std::cell::Cell::get).is_some()
}

impl Open {
    /// An error when the running command was meant for another workspace.
    pub(crate) fn check_meant(&self) -> Result<(), AppError> {
        match MEANT.with(std::cell::Cell::get) {
            Some(meant) if meant != self.opening => Err(AppError::other_workspace()),
            _ => Ok(()),
        }
    }
}

/// Runs one journal call and brings the engine's copy of the samples in
/// line with the file.
///
/// When the file was changed through another handle (a second FlowGo window
/// on the same workspace), everything is loaded again and the call is
/// reported as not done, so the person can look before repeating it.
pub(crate) fn run<F>(open: &mut Open, call: F) -> Result<Option<Step>, AppError>
where
    F: FnOnce(&mut WorkspaceFile) -> Result<Option<Step>, JournalError>,
{
    open.check_meant()?;
    open.file.set_job(JOB.with(|slot| slot.borrow().clone()));
    let result = call(&mut open.file);
    open.file.set_job(None);
    let step = seen(open, result)?;
    if let Some(step) = &step {
        open.follow(step)?;
    }
    Ok(step)
}

/// Passes on what a journal call gave. When the file was changed through
/// another handle, the engine's copy is loaded again first.
pub(crate) fn seen<T>(open: &mut Open, result: Result<T, JournalError>) -> Result<T, AppError> {
    if let Err(JournalError::ChangedElsewhere { .. }) = &result {
        open.file.refresh()?;
        open.reload()?;
    }
    Ok(result?)
}

pub(crate) fn report(open: &Open, step: Option<Step>) -> Result<StepReport, AppError> {
    Ok(StepReport {
        done: step.is_some(),
        label: step.map(|s| s.label),
        state: open.state()?,
    })
}

/// Opens every file and reads what the workspace keeps, on a few threads,
/// and returns the results in the order of `files`.
fn inspect_all(files: &[PathBuf]) -> Vec<Result<Inspected, AppError>> {
    let threads = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(INSPECT_THREADS)
        .min(files.len().max(1));
    if threads <= 1 {
        return files.iter().map(|path| inspect_guarded(path)).collect();
    }
    let chunk = files.len().div_ceil(threads);
    thread::scope(|scope| {
        let workers: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || part.iter().map(|path| inspect_guarded(path)).collect::<Vec<_>>())
            })
            .collect();
        let mut all = Vec::with_capacity(files.len());
        for (worker, part) in workers.into_iter().zip(files.chunks(chunk)) {
            match worker.join() {
                Ok(results) => all.extend(results),
                // Unreachable, because each file is guarded on its own, but a
                // lost thread must not take the other files with it.
                Err(_) => all.extend(part.iter().map(|path| Err(read_bug(path)))),
            }
        }
        all
    })
}

/// [`inspect`], with a bug in reading one file turned into that file's
/// error instead of stopping the app.
fn inspect_guarded(path: &Path) -> Result<Inspected, AppError> {
    std::panic::catch_unwind(|| inspect(path)).unwrap_or_else(|_| Err(read_bug(path)))
}

fn read_bug(path: &Path) -> AppError {
    AppError::internal(format!(
        "{} could not be read because of a fault in FlowGo.",
        file_name(path)
    ))
}
