//! Prepares the Tauri shell where it is built: on Windows, and on other
//! systems only when `--cfg flowgo_shell` is set.

fn main() {
    #[cfg(any(windows, flowgo_shell))]
    tauri_build::build();
}
