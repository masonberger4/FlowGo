//! The Tauri window and its commands.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;

use flowgo_app::{AppError, Reply, Session, SessionConfig, WORKSPACE_EXTENSION, dispatch};
use tauri::Manager;
use tauri::ipc::Response;

use crate::update::{self, Updates};

/// Runs one engine command for the interface.
///
/// The work is done off the window's thread, so the window keeps
/// responding while a large file is read. JSON replies arrive in the
/// interface as values and frames as an `ArrayBuffer`.
#[tauri::command]
async fn engine(
    session: tauri::State<'_, Arc<Session>>,
    command: String,
    args: serde_json::Value,
) -> Result<Response, AppError> {
    let session = Arc::clone(&session);
    let reply = tauri::async_runtime::spawn_blocking(move || dispatch(&session, &command, args))
        .await
        .map_err(|e| AppError::internal(format!("The engine did not finish the command: {e}")))??;
    Ok(match reply {
        Reply::Json(value) => Response::new(value.to_string()),
        Reply::Frame(frame) => Response::new(frame.to_bytes()),
    })
}

/// Shows a file in the system's file manager: selected in Explorer on
/// Windows, and its folder opened elsewhere.
#[tauri::command(async)]
fn show_in_folder(path: PathBuf) -> Result<(), AppError> {
    if !path.is_file() {
        return Err(AppError::not_found(format!(
            "The file is no longer at {}.",
            path.display()
        )));
    }
    file_manager(&path)
        .spawn()
        .map(drop)
        .map_err(|e| AppError::internal(format!("The folder could not be opened: {e}")))
}

#[cfg(windows)]
fn file_manager(path: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    // Explorer reads its own command line: the quotes go around the path
    // alone, which the usual quoting of an argument would not do, and only
    // backslashes will do. A Windows file name cannot hold a quote.
    let path = path.display().to_string().replace('/', "\\");
    let mut command = Command::new("explorer.exe");
    command.raw_arg(format!("/select,\"{path}\""));
    command
}

#[cfg(not(windows))]
fn file_manager(path: &Path) -> Command {
    let mut command = Command::new("xdg-open");
    command.arg(path.parent().unwrap_or(path));
    command
}

/// The workspace FlowGo was started with, as when a workspace file is
/// double-clicked.
fn launch_workspace() -> Option<PathBuf> {
    std::env::args_os().skip(1).map(PathBuf::from).find(|path| {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(WORKSPACE_EXTENSION))
    })
}

/// Records faults in a log file beside FlowGo's settings. The app has no
/// console on Windows, so without this a fault would leave no trace.
fn log_faults(dir: &Path, version: String) {
    let log = dir.join("faults.log");
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log) {
            let _ = writeln!(file, "FlowGo {version}: {info}");
        }
        before(info);
    }));
}

/// Opens the window and runs until it is closed.
pub fn run() -> ExitCode {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // Settings, the fault log and the event cache live in the
            // user's local app data, which is on a local drive.
            let dir = app.path().app_local_data_dir()?;
            fs::create_dir_all(&dir)?;
            // The installer's version, which CI sets, not the crate's.
            let version = app.package_info().version.to_string();
            log_faults(&dir, version.clone());
            app.manage(Arc::new(Updates::new(version.parse()?, dir.join("updates"))));

            let session = Session::new(SessionConfig {
                version,
                ..SessionConfig::under(&dir)
            });
            if let Some(path) = launch_workspace() {
                // A workspace that does not open leaves the start screen,
                // where it can be tried again and the reason is shown.
                let _ = session.open_workspace(&path);
            }
            let session = Arc::new(session);
            // The assistant's tool server listens only while it is turned
            // on in the Assistant settings.
            flowgo_app::assistant::server::serve(&session);
            app.manage(session);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            engine,
            show_in_folder,
            update::update_check,
            update::update_download,
            update::update_install
        ])
        .run(tauri::generate_context!());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FlowGo could not start: {error}");
            ExitCode::FAILURE
        }
    }
}
