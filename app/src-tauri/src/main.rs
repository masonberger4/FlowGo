//! FlowGo's desktop shell.
//!
//! The shell is deliberately thin. It opens one window that shows the
//! interface (`app/`, TypeScript), owns one [`flowgo_app::Session`], and
//! passes every command of the interface to [`flowgo_app::dispatch`]. All of
//! what FlowGo does is in the engine crates, where it is tested without a
//! window.

// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(any(windows, flowgo_shell))]
mod shell;
#[cfg(any(windows, flowgo_shell))]
mod update;

fn main() -> std::process::ExitCode {
    #[cfg(any(windows, flowgo_shell))]
    {
        shell::run()
    }
    #[cfg(not(any(windows, flowgo_shell)))]
    {
        eprintln!(
            "FlowGo's desktop shell is built for Windows 11. On this system, use the test host \
             (cargo run -p flowgo-app --example devhost), or see app/README.md to build the shell here."
        );
        std::process::ExitCode::from(2)
    }
}
