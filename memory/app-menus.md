# Menus: population, workspace and sample right-click menus (PR 80)

- PopupMenu (app/src/ui/PopupMenu.tsx) has groups that open in place, one at a time; Menu.tsx takes sections with headings. Described in app/README.md, "Menus".
- Sample menu: app/src/ui/SampleList.tsx. store.focusSample puts a sample in focus and keeps a selection that holds it. The groups form state lives in SampleList. With several samples selected, the entries carry the number; "New group…" opens the form with those samples ticked.
- "Show in folder": Tauri command show_in_folder in app/src-tauri/src/shell.rs (explorer.exe /select). It compiles in Windows CI; that it opens Explorer is unverified.
- Browser tests: app/e2e/menus.spec.ts. Click the menu item "Analyze" before Cell cycle, t-SNE and so on; the workspace entries are "New…", "Open…", "Save a copy…", "Versions…" (workspace-versions.md), "Close". The dev host stores the path of a shown file in window.flowgoShownFile.
