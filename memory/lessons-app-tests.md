# Lessons: app browser tests and fixtures

- The browser tests serve app/dist, so run `npm run build` before `npm run e2e`. The build runs tsc over e2e/*.ts too, so check its output.
- All spec files share one test host and run in file-name order, and the engine outlives page loads. Each spec opens its own workspace and closes it at the end; one left open breaks the first test of shell.spec.ts.
- Playwright's Locator.count() does not wait. Wait first (expect(first row).toBeVisible()) or use an expect that retries, such as toHaveCount.
- In headless Chromium Ctrl+N does not reach the page; create a workspace from the top bar menu.
- The interface refetches on its own store's revision, so a change made straight through the engine is not shown until the page reloads.
- shell.spec.ts reads page.locator(".count") in strict mode, so a new panel must not reuse the class "count".
- The workspace menu button carries the workspace name, so getByRole("button", { name: "Layouts" }) needs exact: true when the workspace is named similarly.
- The test host's pickSavePath is window.prompt; answer it with page.once("dialog", d => d.accept(path)).
- devhost's /api/call takes {"command", "args"}; a wrong key is silently ignored.
- page.mouse does not scroll, so call scrollIntoViewIfNeeded before boundingBox when dragging. A controlled checkbox with an async change needs click() then expect toBeChecked(), not check().
- Browser specs can run in parallel locally with a config outside the repository that gives each group its own port, its own FLOWGO_E2E_DIR and the prebuilt target/debug/examples/devhost.
- The repository has no prettier config, so prettier reformats existing files; use it on new files only.
- A test that clicks at plot positions worked out earlier catches any layout shift of the plot.
- The fixture cytek_header_only_fcs3.1.fcs says 20000 events and holds 0, so relink refuses it; add named fixtures, not the whole folder.

## Interface code
- A box that takes focus must open on pointer up, not pointer down, or the canvas takes focus back on mousedown.
- Two interface files whose names differ only in case build on Linux and fail the Windows CI job with TS1261.
- A setup stored whole (LEGENDplex, qFACS) sends its edits through `EditQueue` and shows each at once; sent side by side, one of two quick edits was lost. Undo waits for the queue (`Store.holdSteps`): pressed while an edit was on its way, it left the undone edit on the screen.
- Read store state after an await, not before, or a click made meanwhile is undone.
- An edit that sets state after it has read the samples again can finish after a later undo. The offer of a moved gate came back that way, on an undone change (store.ts `steps`, PR 108).
- The top bar has no spare width at 1280 px. Put new tools in the Analyze menu.
- When splitting the browser specs into parallel groups, give shell.spec.ts its own engine or run it first: it expects no workspace to be open.
- The Analyze button is named "Analyze: Compensation" and so on while a screen is open: match /^Analyze/. The sample list draws only the visible rows, so filter for a well such as H12 before clicking it. The fortessa test file names no stains: use writeSyntheticFcs for a test that needs stained markers.
- A gate tool's letter key is ignored while the plot is loading (the tools are disabled then), and a plot can load a second time after its tools were first enabled. A browser test that presses the key once failed in CI that way once (tiles.spec.ts, PR 91); press inside `expect(...).toPass()`. The cause of the second load was not traced.
- The heat map draws 96 empty wells ("A1: no sample") until its numbers are there, so a browser test that clicks a well by `/^A1:/` can hit the empty one and lose the click (math.spec.ts, PR 108: 3 of 40 runs under load). Wait for the number: `/^A1: \d/`.
