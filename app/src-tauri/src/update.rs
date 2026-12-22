//! Updating FlowGo: the interface's commands over [`flowgo_update`].

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};

use flowgo_app::AppError;
use flowgo_update::{INSTALLER_ARGS, Update, UpdateError, Updater, Version};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

/// What the shell keeps about updates while it runs.
pub struct Updates {
    updater: Updater,
    /// The newer version last found.
    found: Mutex<Option<Update>>,
    /// Its installer, once downloaded and checked. Only this file is ever
    /// started, never a path the interface sends.
    installer: Mutex<Option<PathBuf>>,
}

impl Updates {
    /// Keeps installers in `dir`.
    pub fn new(current: Version, dir: PathBuf) -> Updates {
        Updates {
            updater: Updater::new(flowgo_update::RELEASES, current, dir),
            found: Mutex::default(),
            installer: Mutex::default(),
        }
    }
}

fn update_error(error: UpdateError) -> AppError {
    AppError::new("update", error.to_string())
}

/// Runs blocking work off the window's thread.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, UpdateError> + Send + 'static,
) -> Result<T, AppError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| AppError::internal(format!("The update did not finish: {e}")))?
        .map_err(update_error)
}

/// The published version when it is newer than this one.
#[tauri::command]
pub async fn update_check(updates: State<'_, Arc<Updates>>) -> Result<Option<Update>, AppError> {
    let updates = Arc::clone(&updates);
    blocking(move || {
        let found = updates.updater.check()?;
        *updates.found.lock().unwrap_or_else(PoisonError::into_inner) = found.clone();
        Ok(found)
    })
    .await
}

/// Downloads the version last found, sending the bytes received so far.
#[tauri::command]
pub async fn update_download(
    updates: State<'_, Arc<Updates>>,
    progress: Channel<u64>,
) -> Result<(), AppError> {
    let updates = Arc::clone(&updates);
    let update = updates
        .found
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .ok_or_else(|| AppError::invalid("There is no update to download"))?;
    blocking(move || {
        // A hundred steps are plenty for a progress bar.
        let step = (update.size / 100).max(1);
        let mut next = 0;
        let path = updates.updater.download(&update, |bytes| {
            if bytes >= next {
                next = bytes + step;
                // The window may have been closed meanwhile.
                let _ = progress.send(bytes);
            }
        })?;
        *updates.installer.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
        Ok(())
    })
    .await
}

/// Starts the downloaded installer and closes FlowGo. The installer replaces
/// FlowGo and starts it again.
#[tauri::command]
pub fn update_install(app: AppHandle, updates: State<'_, Arc<Updates>>) -> Result<(), AppError> {
    let installer = updates
        .installer
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .ok_or_else(|| AppError::invalid("The update has not been downloaded"))?;
    Command::new(installer)
        .args(INSTALLER_ARGS)
        .spawn()
        .map_err(|e| AppError::new("update", format!("The installer could not be started: {e}")))?;
    app.exit(0);
    Ok(())
}
