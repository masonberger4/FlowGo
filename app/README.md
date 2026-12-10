# The FlowGo interface and shell

```
app/
  src/            the interface (TypeScript, React)
    host/         the one way out of the web view: engine commands, file dialogs, dropped files
    engine/       the engine's reply types and the frame decoder
    state/        the store: the interface's state and its actions
    ui/           the screens
    plot/         the plot surface, the painter and the colour ramp
    styles/       design tokens and the stylesheet
  tests/          unit tests (Vitest)
  e2e/            browser tests against the real engine (Playwright)
  src-tauri/      the desktop shell (Rust, Tauri 2): package flowgo-desktop
```

## How the parts fit

The interface never touches events. It sends a command name and JSON
arguments to the engine and gets JSON or a frame of binned counts back. The
commands are listed in `crates/flowgo-app/src/api.rs`.

It reaches the engine through a `Host` (`src/host/host.ts`), and there are two:

* **The Tauri shell** (`src-tauri`), which is the app. Its single command,
  `engine`, passes everything to `flowgo_app::dispatch`.
* **The test host** (`crates/flowgo-app/examples/devhost.rs`), a small local
  web server around the same `dispatch`. It serves `app/dist` to an ordinary
  browser, which is how the browser tests run on Linux and how the interface
  can be worked on without Windows. System dialogs do not exist in a browser,
  so there a path is typed into a prompt.

A feature added to `dispatch` is reachable from both with no other change.

## Commands

```sh
npm ci                 # once
npm run check          # type-check
npm test               # unit tests
npm run build          # type-check and build app/dist
npm run e2e            # browser tests; builds and starts the test host itself, needs app/dist
npm run tauri dev      # Windows: run the app against the Vite dev server
npm run tauri build    # Windows: build the installer into target/release/bundle/nsis
```

The interface in a browser, against the real engine:

```sh
npm run build
cargo run -p flowgo-app --example devhost -- --ui app/dist --data /tmp/flowgo-dev   # from the repository root
# then open http://127.0.0.1:4317
```

`npm run dev` serves the interface with live reload on port 1420 and sends
its engine calls to a test host on port 4317.

## The shell on Linux

FlowGo ships for Windows 11 only, and on any other system the package
`flowgo-desktop` builds as a stub that says so. That keeps
`cargo test --workspace` free of web view libraries. To look at the real
shell on Linux, install the libraries Tauri lists for Linux
(`libwebkit2gtk-4.1-dev` and friends) and switch it on:

```sh
npm run build
RUSTFLAGS="--cfg flowgo_shell" CARGO_TARGET_DIR=/tmp/flowgo-shell-target \
  cargo build -p flowgo-desktop --features tauri/custom-protocol
/tmp/flowgo-shell-target/debug/flowgo [workspace.flowgo]
```

A separate target folder keeps the changed `RUSTFLAGS` from rebuilding the
whole workspace. A check of the workspace for Windows from Linux
(`cargo check --target x86_64-pc-windows-msvc`) needs
`--exclude flowgo-desktop`.

## Plots, gates and scales

A plot is asked for with `plot.frame`: a sample, one or two parameters and
a population. The engine answers with counts in even steps of each axis as
it is drawn (a grid for two parameters, a row of bins for one) and with the
axes ready to draw: ticks placed and labelled, and the axis's curve, the
data value at 1,025 evenly spaced positions. `src/plot/axes.ts` turns a
position into a data value and back along that curve (`valueAt`,
`positionOf`), which is all the interface needs to place a gate, so a new
axis scale in the engine needs no change here.

`src/plot/PlotSurface.tsx` paints a frame on a 2D canvas. It does not use
WebGL, so it draws the same on a machine with no usable graphics card; the
browser tests run with the GPU switched off. A second canvas lies over the
plot for what is drawn on top of it: the crosshair now, and gates through
the `overlay` callback, which gets a function from plot positions to pixels.

The store (`src/state/store.ts`) holds the gating tree of the sample in
focus (`tree`, from `gates.tree`), the population the plot shows (`view`)
and the one that is picked (`picked`), and has one action per edit:
`addGate`, `editGates`, `renameGate`, `removeGates`, `copyGates` and
`setScale`. Each is one engine command and one step of undo. Stepping to
another sample keeps `view` and `picked` by the populations' names, since
ids are a sample's own. The shapes of gates, scales and statistics are in
`src/engine/types.ts`, and their rules in `crates/flowgo-app/src/gating.rs`.

To time the engine's part of a redraw on any FCS file:

```sh
cargo run --release -p flowgo-app --example plotbench -- some.fcs   # from the repository root
```

## Compensation and unmixing

The compensation screen (`src/ui/comp/`, state in `src/state/comp.ts`,
styles in `src/styles/comp.css`) is reached from the top bar. The person
picks the control samples and says what each one is for: unstained, a
single stain with its name, or left to FlowGo. `comp.run` builds the matrix
from them and stores nothing: it answers with every control as the engine
read it, the signatures and the matrix, which the screen draws as lines
over the detectors (`SpectrumChart.tsx`) and as a table (`MatrixTable.tsx`).
For a spectral instrument the engine can also find the autofluorescence of
the unstained controls and add it to the matrix as rows of its own.

`comp.apply` stores the matrix that is shown and gives it to the chosen
samples, as one step of undo. Stored matrices are listed with `comp.list`
and can be shown, given to more samples, taken off them or deleted
(`comp.get`, `comp.assign`, `comp.remove`), each one step. The screen's
store hands the workspace state of each of these to the main store
(`Store.adopt`), so undo and redo stay in one place, and it reads the
stored matrices again whenever the workspace's revision changes. The
commands' rules are in `crates/flowgo-app/src/comp.rs`.

The chart gives each stain one of eight colours, in a fixed order that
keeps neighbours apart for people who see colours differently
(`--comp-series-1` to `-8` in `comp.css`, for both themes). A ninth stain
and autofluorescence are grey and told apart by the legend and by hovering.

## Design

FlowGo's look is its own. Colours, type and radii are tokens in
`src/styles/tokens.css`, for a light and a dark theme that follow the
system. Density uses one hue from light to dark (dark to light on the dark
theme), which leaves the other hues free for gates and overlays. Icons are in
`src/ui/icons.tsx`, drawn for FlowGo.
