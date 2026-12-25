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

The holiday look: through December the welcome screen shows the "Flow Ho Ho"
logo (`src/ui/season.ts`), and CI builds the installer with the holiday icon by
adding `--config src-tauri/tauri.holiday.conf.json`. Both go back to the
regular look on 1 January with no change to the code.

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

An axis title on the plot is a button (`PlotSurface`'s `onAxisTitle`): a
click opens `src/plot/AxisPicker.tsx`, the list of the sample's parameters,
with a box to type part of a name into and, under the list, the way to the
axis's scale. The sections of the list, two of them folded, are worked out by
`parameterSections` in `src/state/markers.ts`; a search looks into all of
them. Under a histogram the y title lists count and percent of peak. All
wells, whose plots are too small for titles, has the two in a row under them.

The edges between the plot and the panels beside it are dragged to resize
them (`src/ui/PanelEdge.tsx`). The widths are kept on the computer, not in the
workspace.

Above the plot, a list with **One plot**, **Gating path** and **All wells**
chooses what the panel shows (`plot.mode` in the store). The gating path has a plot for
each gate from all events down to the population picked in the tree, on the
parameters that gate was drawn on, then the gates drawn inside it. All wells
repeats the plot, with its parameters and population, for every sample with
the same plate and parameters, or for the samples selected, at their places
on the plate when each names a well of its own. A click on a plot opens it in
One plot. What to show is worked out in `src/plot/steps.ts`; `src/ui/MultiPlots.tsx`
lays it out; `src/plot/PlotTile.tsx` is one plot, which asks for its events
only when it is scrolled near, four plots at a time, on a coarser grid
(`bins` of `plot.frame`), and has a canvas only while it is near. Tests:
`tests/steps.test.ts` and `e2e/tiles.spec.ts`.

The **Compare** list of One plot chooses a control (`plot.control` in the
store): its events lie in grey behind the sample's, or its histogram behind
the sample's, and the line under the plot gives both percents of the picked
gate. `src/ui/Compare.tsx` asks `plot.frame` for the sample in focus with
`control` naming the other sample. The engine then counts the control's events
on the scales and in the gates of the sample in focus, whatever gates and
scales the control has of its own, and finds the parameters by name. The
choice stays while stepping through samples, and nothing is drawn while the
control itself is in focus. Test: `e2e/compare.spec.ts`.

The **Fit** size of All wells makes the plots as large as the panel has room
for (`fitSize`), so a 96-well plate shows without scrolling. Plots that come
out small have no heading, percent or sentence; hovering gives the well's
name and its percent.

While a population is picked in the gating tree, the sample list shows its
percent of its parent and its count in every sample, in place of the events,
and both columns sort. `src/state/shares.ts` asks the engine for them
(`plate.heatmap`, eight samples at a time). A sample is marked, in the list
and with an orange frame in All wells, when its percent is more than 3.5
robust standard deviations (from the median absolute deviation) and more than
2 percentage points from the median of the samples with its plate and
parameters, of which there must be at least five. The engine decides
(`plate.far`); right-clicking a marked sample shows why, step by step.

Samples with an automatic gate that FlowGo marked as worth a look have a dot
in the sample list. "N worth a look" above the list shows only those, the ones
whose gate changes the results most first (`src/state/doubtful.ts`, engine
command `gates.doubtful`). Selecting one shows the marked gate in the plot it
was placed on, and N goes on to the next. Test: `e2e/auto.spec.ts`.

A gate that was placed automatically, or copied from another sample, a group
or a template, has "Why the gate is here" in its right-click menu: the rule
that placed it and, for a copy, where it came from.

After a gate is moved, the line under the plot says that it changed on this
sample only and offers to apply the sample's gates to its plate or to other
samples (`src/ui/MovedGate.tsx`; `moved` in the store). Samples of a
synchronized group get no offer, since their gates have moved together.

The scale editor (`src/plot/ScaleEditor.tsx`) asks the engine for a scale
fitted to the events the plot shows (`scales.fit`: a sample, a parameter, a
kind of scale and the population) when a kind of scale is picked or "Auto
scale" is pressed, and applies the answer with `store.setScale`, so a fit
is one step of undo. What a fit looks for is in
`crates/flowgo-app/src/fit.rs`.

To time the engine's part of a redraw on any FCS file:

```sh
cargo run --release -p flowgo-app --example plotbench -- some.fcs   # from the repository root
```

## FlowJo workspaces

`src/ui/flowjo/FlowJoImport.tsx` is the screen behind "Open FlowJo
workspace" (the workspace menu, the welcome screen, or a `.wsp` file dropped
on the window). Its state and actions are in `src/state/flowjo.ts`, beside
the main store, and its styles in `src/styles/flowjo.css`. It shows what the
file holds and which FCS files were found before anything is imported; a
folder can be added to the search. After the import it evaluates every
imported sample and shows FlowGo's counts beside the counts FlowJo stored.
"Save for FlowJo" is in the workspace menu. The engine side is
`crates/flowgo-app/src/flowjo`, which says what a save carries over.

The browser tests for it (`e2e/workspace-flowjo.spec.ts`) have FlowGo write
the `.wsp` file they open, so no workspace file is kept in the repository.

## The gating tree and statistics panels

At the right of the workbench, `src/ui/GateTreePanel.tsx` lists the
store's `tree` under "All events": each population with its count, its
percent of its parent and its percent of the sample, or with the engine's
`problem` where the sample cannot evaluate it. A click picks a population
(`picked`) and turns the plot to its gate: the events it was gated from, on
the axes it was drawn on (`store.showGate`). A double-click or Enter plots
the events in it (`view`), on the axes of the next gate in it
(`store.showPopulation`). The plot's axes and type are in the store
(`plot`), so they stay while another screen is open. The picked
population is renamed in place (F2) and deleted with what is gated from it
(Del), from the panel's head, the keys or a right-click. "Apply to" copies
the sample's gates and scales to every other sample (`store.copyGates`) or
to a group (`store.copyGatesTo`): the samples selected in the list, the
rest of the sample's plate, or the samples with its panel. FlowGo has no
named groups yet. Branches are closed by the names down to them, so they
stay closed from sample to sample.

`src/ui/StatsPanel.tsx` asks `stats.compute` for the picked population:
its count and frequencies, and the median, mean, geometric mean, SD, CV,
robust SD and robust CV of each chosen parameter. It asks again when the
sample, the workspace's revision, the population or the choice changes.
The chosen parameters are kept by name in the web view's local storage, a
preference of the computer and not part of a workspace. The copy button
puts the numbers on the clipboard in full, tab-separated. Statistics are
not stored in the workspace, so they do not reach table export.

A derived number is shown inside `MathNumber` (`src/ui/math`): a click opens
its math, the formula with the actual inputs and each step, from the
engine's `math.*` commands. `memory/show-math.md` says how to add it to
another kind of number.

What the panels show is worked out in `src/ui/gateTree.ts` and
`src/ui/statistics.ts`, without React, and covered by the unit tests. The
panels' styles are in `src/styles/panels.css`, which the panels import
themselves; it loads before `app.css`, so it wins by selector, not by
order.

## Menus

Right-click menus are `src/ui/PopupMenu.tsx`: a short list whose groups open in place, one at a time (click, or the right and left arrow keys). The gating tree's has Show in the plot, Rename, Apply gates to, Export, Analyze and Delete.

A right-click on a sample (`src/ui/SampleList.tsx`) puts it in focus and keeps a selection that holds it. "Apply its gates to" and "Keywords" are about that sample; "Add to group" and "Remove from workspace" act on the whole selection. "Show in folder" is the shell's own command (`show_in_folder` in `src-tauri/src/shell.rs`), as it reaches Explorer and not the engine.

The workspace menu lists its entries under headings (`MenuSection` in `src/ui/Menu.tsx`).

## Copies and versions

Every edit is on disk when it is made, so there is no save step. For going back further than undo, the workspace menu has two entries:

- "Save a copy…" writes the open workspace, with its undo history and versions, to a second file and stays in the first. It never replaces a file.
- "Versions…" (`src/ui/Versions.tsx`, `src/state/versions.ts`) saves the workspace as it is under a name, inside the workspace file, and goes back to a saved version. Going back is one step of undo, and the work until then is kept as a version of its own. Deleting a version is for good, so it asks first.

## Sample groups

Named groups like FlowJo's, above the sample list (`src/ui/groups/`, `src/state/groups.ts`; the engine's side is `crates/flowgo-app/src/groups.rs`).

- A group has a name, samples put in by hand, and optionally rules on keyword values ("File name contains comp"). A live group also takes samples that are added later and fit its rules.
- A click on a group narrows the sample list to it. "All Samples" is always there and is not stored.
- A right-click on a group applies the gates of the sample in focus to the group and all its members, puts the selected samples in or takes them out, renames it or removes it. Every one of these is a step of undo.
- A group holds the gates that were applied to it, so a sample that joins a live group later gets them in the same step that adds the sample.
- "One group per value" makes a live group for each value the samples have for a keyword.
- Synchronize Gates (right-click a group; the row shows "sync"): a gate added, moved, renamed or removed on one member changes the same way on the group and every other member, in the same step of undo (`SyncTree` in `crates/flowgo-analysis`). Gates are matched by their path of names, so a gate keeps its id. A member's own gate, which the group did not hold, stays on that member; a gate added while the group is synchronized becomes the group's. Changing an axis scale on one member changes it on all. The flag goes in and out of FlowJo workspaces as the group's `synchronized` setting.

- FlowJo workspaces: "Open FlowJo workspace" brings in every group of the file but "All Samples", with its colour, rules, members and its own gates, and "Save for FlowJo" writes groups made, changed or removed in FlowGo; a group nobody touched goes back exactly as FlowJo wrote it (`crates/flowgo-app/src/flowjo/groups.rs`). Only the rule comparison "Contains" was seen in a FlowJo file; the names written for the others are not verified.

Not built yet: rules on keywords the sample list does not keep, and editing a group's rules after it is made (the engine's `groups.update` can).

### Plate maps

"Plate map…" in the workspace menu and in a sample's right-click menu (`src/ui/keywords/PlateMap.tsx`) sets what each well holds, such as cell line, stain and dose, for all wells at once.

- Paste it from Excel, or choose an Excel or CSV file: a list with a Well column, or plate layouts with 1, 2, 3 along the top and A, B, C down the side. "Save a list to fill in…" writes the samples to Excel with empty columns.
- The preview shows what every sample would get, and says what is unclear. Nothing is set before "Apply", which is one step of undo.
- The values show in the sample list, under the name, and on hover in All wells and the heat map. The filter finds them, and so do groups, table columns and Save for FlowJo.

### Results by condition

In the table editor, "One row per" turns a table from one row per sample into one per condition: each combination of the plate-map columns that are ticked, with the mean, SD and number of wells (n) of every statistic (`src/ui/tables/ConditionsForm.tsx`, `src/state/conditions.ts`).

- "Compare by" and "Control" set each condition against a control, as a ratio or a difference. "Control with the same" says what the two have in common, such as the cell line, and "Another control for some" gives a stain its own isotype, or none.
- "Add percent positive" places a gate on each stain of the table, sample by sample, that begins at the 99th percentile (or another) of its control's cells, and shows the percentage after the median (`gates.auto.positive`). "Details" of the message says which controls are doubtful, such as one with a bright tail, and which samples got no gate. Cells off the instrument's scale do not decide where a gate begins and count as positive. "Leave out a bright tail of the control" begins the gate at the percentile of the control's main group instead. Again after a change: the gates move.
- A click on a number opens its math, down to the wells. An Excel export has a sheet with the wells; the Tableau export has a row per condition and statistic.

## Layouts

The layouts screen (`src/ui/layouts/`, state in `src/state/layouts.ts`; the engine's side is `crates/flowgo-app/src/layout.rs` and `crates/flowgo-layout`) opens from the top bar's Layouts button. Left: the list of layouts, with new, rename and remove. Middle: the page, which is the engine's own picture (`layouts.render`), so what is on screen is what Export PNG writes; a box over each item picks it, drags it and resizes it by its corners. Right: the picked plot's parameters, histogram height, legend, gates (the gates drawn out of the population shown, with the gating tree's percentages), place and size, and its layers (sample, population, colour, legend text, order), or the picked text's words, letter size, colour, the line around its box, place and box. Add text puts a text box on the page, drawn as FlowJo draws one: the words start 8 points inside the box and do not wrap, the box grows to fit them and cannot be made smaller than they need, and it has a black line around it that the settings can recolour or take away. Enter in the words field starts a new line (Ctrl+Enter or leaving the field stores it). A new plot starts as a histogram overlay of the samples selected in the sample list. Export PNG asks for a path and writes at 72, 150, 300 or 600 dpi. Every change is one `layouts.update` and one step of undo.

Overlays by condition ("Overlays by condition…", `layouts.overlays`) make a page for a plate in one step from its plate map: a plot for each value of one column, such as the cell line, and in it a curve for each value of another, such as the stain. A value has the same color in every plot, with one key at the top of the page; a control can be drawn in grey behind the others. Every well keeps its own curve. The page is an ordinary layout that can be changed and exported.

Batch: the bar under the toolbar repeats the layout over the samples of a group, like FlowJo's iteration by sample. Pick a group and the page shows the layout for one of its samples at a time (`layouts.render` with `sample`); the arrows step through them. On each sample's page every layer shows that sample, with the population that has the same path of names in its gates, except layers ticked Control, which stay as they are. Export batch (`layouts.batch`) writes a PNG of the whole page per sample, named with a number and the sample's name, or a grid of tiles (each tile is the part of the page the items take; one across gives a row per sample), which goes on in a further image when one is full. Pages are counted and written one at a time, so a whole plate takes the memory of one page. The group and arrangement are choices of the screen and are not stored in the layout.

FlowJo workspaces: "Open FlowJo workspace" brings in every layout of the file, with its page, each plot's box, parameters, legend switch and layers (colour, legend text, control), and each text box's box, words, letter size, colour and the line around it, and "Save for FlowJo" writes layouts made, changed and removed in FlowGo; a layout nobody touched goes back exactly as FlowJo wrote it, and of a changed one only the changed plots and text boxes are written (`crates/flowgo-app/src/flowjo/layouts.rs`). A text box is FlowJo's `StyledText` figure. FlowGo shows its words in one size and colour (the first of each), without bold or italic; those stay in the file as long as the words, size and colour are not changed in FlowGo, so a box that is only moved or resized keeps FlowJo's formatting. What does not come in stays in the FlowJo file: figures other than plots and text boxes, and layers of samples or populations that were not imported. FlowJo 10 opened a workspace with a layout changed in FlowGo and a layout made in FlowGo, without a warning, and drew them: plots resized in FlowGo at their sizes (a plot's size is written as FlowJo keeps it, a scale of its box of 256 points), and text boxes changed and made in FlowGo. That test is where FlowGo's text box rules come from: FlowJo kept a long line on one line and drew its box wider, with a line around every box. FlowJo has not yet opened a text box that FlowGo wrote without a line around it.

Not built yet: JPEG, gates drawn on layout plots.

## Plate heat maps

**Heat map** in the top bar's Analyze menu shows the samples as the wells of a plate, each coloured by one statistic of one population, like FlowJo's plate heat map. The choices are the samples (all, one plate when the files name several, or a group), the population by its path of names in the gating tree, the statistic (count, the frequencies, median, mean, geometric mean, SD, CV and their robust forms) and, for a statistic of a parameter, the parameter by its short name.

The engine does the work in one command, `plate.heatmap` (`crates/flowgo-app/src/plate.rs`): for each sample it finds the population by name, computes the statistic the same way `stats.compute` does, and answers the well's row and column with the value. A well comes from `$WELLID` (`A01` on the A8, `A2` on the ZE5), or else from the start of the file name. A sample that lacks the population or the parameter keeps its well, drawn plain with the reason in its tooltip. The plate is 8 by 12 wells and grows to 16 by 24 when a sample sits outside that.

Colours run between the smallest and largest value on the plate, on the plots' own ramp unless another scheme is chosen under **Colors** beside the scale (`src/ui/heatmap/schemes.ts`: single hues, Viridis, Magma, and blue to red through a neutral middle; **Reverse** turns a scheme round). The choice is remembered on the computer, not in the workspace. A click shows a well's value, a double click opens its sample, and **Copy plate** puts the grid on the clipboard as a table. Files: `src/state/heatmap.ts`, `src/ui/heatmap/`, `src/styles/heatmap.css`; tests `tests/plate.test.ts`, `tests/heatSchemes.test.ts`, `e2e/heatmap.spec.ts` and `crates/flowgo-app/tests/plate.rs`.

**Save picture…** writes the plate to a PNG, JPEG, SVG, PDF or PowerPoint file with the colours chosen, through `plate.export` (`crates/flowgo-app/src/plate_picture.rs`). The page is always white, with the light theme's colours.

Not built: a colour scale with chosen ends or a logarithm, saving a heat map in the workspace, and FlowJo's own heat map settings from a `.wsp`.

## Compensation and unmixing

The compensation screen (`src/ui/comp/`, state in `src/state/comp.ts`,
styles in `src/styles/comp.css`) is reached from the top bar's Analyze menu
(`src/ui/AnalyzeMenu.tsx`). The person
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

**Build and apply** does the whole step at once (`comp.unmix`): it builds
the matrix from the listed controls, stores it and gives it to the samples
chosen at the top (all, the selected ones, a plate or a group). The controls
can be taken from the samples' names or from a control map (`comp.propose`),
which is a list of control wells kept on the computer under a name
(`comp.maps`, `comp.map_save`, `comp.map_remove`), so the next plate with
the same layout needs only its map (`src/ui/comp/PlatePanel.tsx`).

Both ways of building pass the samples chosen at the top, and the engine
looks at their events for light that no row of the matrix explains, such as
that of a dye without a control. It is said above the grades, and again when
the stored matrix is opened.

The chart gives each stain one of eight colours, in a fixed order that
keeps neighbours apart for people who see colours differently
(`--comp-series-1` to `-8` in `comp.css`, for both themes). A ninth stain
and autofluorescence are grey and told apart by the legend and by hovering.

## qFACS

The qFACS screen (`src/ui/qfacs/`, state in `src/state/qfacs.ts`, styles in
`src/styles/qfacs.css`) turns PE fluorescence into antigens per cell with
Quantibrite PE beads (`crates/flowgo-qfacs`). `qfacs.import` reads the qFACS
setup workbook (Experiment, Beads, Reagents, Cell_Lines, Plates, Layout) and
stores it in the workspace under the journal kind `qfacs.setup`, beside each
plate's samples and each bead run's bead sample and four bead gates; that and
every `qfacs.set` are one step of undo. `qfacs.run` measures through FlowGo's
own gates, as `stats.compute` does: the live gate's count and the PE
parameter's geometric mean in every layout well (placed by `$WELLID` or by the
well the file name starts with), and the PE geometric mean in each bead gate.
A gate is named by its name, or by its path (`Cells/Live`) where the name is
not unique. A plate with no samples chosen takes the samples whose plate
keyword is its ID or, with one plate, every sample but the beads. The screen
shows the inputs, the plate map, the bead curve, both antigens-per-cell tables
with their flags and the binding curves; `qfacs.export` writes the results
workbook. `qfacs.template` (the button "Blank workbook…") saves an empty setup
workbook to fill in and import; it needs no workspace. The commands' rules are in `crates/flowgo-app/src/qfacs.rs`.

The LEGENDplex screen (`src/ui/legendplex/`, `src/state/legendplex.ts`,
`src/styles/legendplex.css`; top bar button "LEGENDplex") reads analyte
concentrations from bead-based multiplex assays (`crates/flowgo-legendplex`).
The setup (kit panel: analyte, bead set A or B, bead ID, top standard, units;
the standard dilution and top level; the standard wells by level; the sample
wells with names and dilutions; the settings) is stored under the journal kind
`legendplex.setup` beside where the bead values come from, and every
`legendplex.set` is one step of undo. `legendplex.run` places each sample by
`$WELLID` or by the well its file name starts with and takes each well's beads
from one of two sources: automatic (FlowGo gates Beads A and B on the chosen
FSC and SSC and each bead ID on the classification channel, on the well's
events streamed from the cache, optionally within a parent population, and
takes the reporter's median), or a FlowGo gate per analyte (the reporter's
median and the gate's count through `stats.compute`'s path). It then fits the
standard curves and reads the concentrations. The screen shows the setup form,
the concentrations grid with flags, a standard curve per analyte with the
samples on it and every well; `legendplex.export` writes the results workbook.
The commands' rules are in `crates/flowgo-app/src/legendplex.rs`.

## Design

FlowGo's look is its own. Colours, type and radii are tokens in
`src/styles/tokens.css`, for a light and a dark theme that follow the
system. Density uses one hue from light to dark (dark to light on the dark
theme), which leaves the other hues free for gates and overlays. Icons are in
`src/ui/icons.tsx`, drawn for FlowGo.
