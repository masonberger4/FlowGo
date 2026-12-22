# App shell (crates/flowgo-app, app/, app/src-tauri; PR 6)

- crates/flowgo-app: Session and `dispatch(session, name, json)`, the single door between interface and engine; command list in `src/api.rs`. Journal kinds "sample" (id = decimal from Edit::new_id) and "panel" (id = 24 hex of a content hash), values JSON. sample.remove deletes only the sample object, so its gates stay stored and undo restores them.
- app/: TypeScript, React, Vite, Vitest, Playwright. app/src-tauri: package flowgo-desktop, Tauri 2, NSIS installer for the current user, .flowgo file association.
- flowgo-desktop is a stub on systems other than Windows, so `cargo test --workspace` on Linux needs no web view. The real shell builds on Linux with `RUSTFLAGS="--cfg flowgo_shell"` (app/README.md).
- Test host: `cargo run -p flowgo-app --example devhost -- --ui app/dist --data DIR [--port 4317]` serves the built interface against the real engine in a browser. It answers POST /api/call only with the header x-flowgo-dev; the body is {"command", "args"}.
- In app/: `npm ci`; `npm run build` (type-check, builds app/dist); `npm test`; `npm run e2e` (starts the test host itself); `npm run tauri build` (Windows).
- The Windows CI job uploads the installer as artifact FlowGo-windows-installer (kept 30 days); merged ones are published as releases ([app-updates](app-updates.md)). The installer has been run on Windows.

## Defaults, none a settled decision
- Density plots in one hue (teal) from light to dark, not a rainbow; light and dark themes that follow the system.
- New workspace never replaces an existing file; it refuses and says so.
- Event cache and settings live under the user's local app data folder (dev.flowgo.desktop); there is no setting yet to move the cache.
- The installer is not code-signed, so SmartScreen asks on first run.
