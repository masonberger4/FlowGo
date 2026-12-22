# App updates, version numbers and releases (crates/flowgo-update, app/src-tauri/src/update.rs, app/src/state/updates.ts)

- On main, once the other CI jobs pass, the `release` job (tools/publish-release.sh) publishes release `v0.1.N` with the installer and `latest.json` (version, size, sha256). It skips a merge that touches only notes, Markdown, `.claude`, `.github` or `tools`.
- N is the run number of ci.yml, which pull requests use up too, so numbers skip. The crates and tauri.conf.json stay at 0.1.0: CI passes the version to `tauri build` as a `--config` file, merged with the holiday one. Inside the app, ask `Session`'s config or `package_info()` for the version, never CARGO_PKG_VERSION.
- The app reads `releases/latest/download/latest.json`, not the GitHub API, which allows 60 requests an hour for everyone behind one address.
- It checks once when it starts, silently when there is no connection, and from "Check for updates…" or the version in the status bar. Download and install are each a click.
- Install starts the installer with `/P /R /UPDATE`, the arguments of Tauri's own updater plugin, and exits. The passive installer closes every running FlowGo without asking, so a second window loses its question about saving for FlowJo; its workspace is saved all the same.
- CI's step "Update a running FlowGo" (tools/check-update.ps1) runs the installer that way over a running copy. The browser tests cover the dialog with a stand-in for the download.

## Choices
- Tauri's updater plugin was not used: it needs a signing key kept as a repository secret, and losing the key ends updates for every installed copy. Here the trust is HTTPS and the repository's account; the digest catches damaged downloads, not a taken-over account. The installer is not code-signed either.
- Versions before the first release (all called 0.1.0) have no check: install once by hand.
