# FlowGo

A flow cytometry analysis app for Windows 11, built so that it does not crash
and does not run out of memory on large, multi-plate experiments.

The engine is written in Rust. The desktop shell is Tauri, and the interface
is TypeScript and holds no event data: it asks the engine for small results
and paints them.

## Status

Phase 1, the engine foundation, is done. Phase 2, the analysis engine, is
under way.

| Crate | What it does |
|---|---|
| [`crates/flowgo-fcs`](crates/flowgo-fcs) | Reads FCS 2.0, 3.0, 3.1 and 3.2 list-mode files. Never panics on bad input, keeps long keyword values on disk until asked for, and reads events in bounded blocks. Also writes FCS 3.1 files of 32-bit floats, one event at a time, for exporting populations. |
| [`crates/flowgo-cache`](crates/flowgo-cache) | The event cache and the memory budget. Copies the parameters that are used into column files on a drive the user chooses, and reads them a window at a time under a fixed budget (2 GiB by default) that drops the least recently used windows when it is full. The cache has a size cap and can be deleted at any time, because it rebuilds from the FCS files. |
| [`crates/flowgo-comp`](crates/flowgo-comp) | Compensation and spectral unmixing. Reads the matrix an instrument stored in an FCS file and the matrices FlowJo writes in workspaces and matrix files, builds a matrix from single-stain controls (cells or beads, with autofluorescence as a signal of its own), finds the autofluorescence signatures of unstained cells automatically and removes them as matrix rows or cell by cell, and applies it. The results are stored in the event cache as derived columns and are computed again when the matrix changes. |
| [`crates/flowgo-bench`](crates/flowgo-bench) | The benchmark harness. Scans a set of FCS files directly and through the cache, checks that both give the same values, and reports the time and the peak memory of each pass. Also writes synthetic FCS files of any size. |
| [`crates/flowgo-journal`](crates/flowgo-journal) | The workspace file. Every edit is a command written to disk as it is made, in one SQLite transaction with its changes, so there is no save step and a crash, a kill or a power cut loses nothing. Undo and redo write back the values the journal recorded, and the undo history is still there after the app is reopened. It knows nothing about gates or matrices: any feature stores its objects in it and gets undo for free. |
| [`crates/flowgo-gate`](crates/flowgo-gate) | The gating engine and the statistics. Gates are evaluated the way FlowJo evaluates them, on a 256-step grid per axis, so a gate has the same count as in FlowJo. Polygon, rectangle, range, quadrant and ellipse gates, inverted gates and boolean gates, in a tree, with counts, frequencies, means, medians and FlowJo's other statistics. A sample is read once in bounded blocks, and a population costs one bit per event. After an edit only the populations it can have changed are computed again. Gates, populations and axis scales have an exact byte encoding for the workspace file. Automatic gates (`auto`): the outline of the cluster under a point, as FlowJo's Autogate tool draws it, and a nested series (cells, single cells, live) fitted to each sample of a plate; they come out as ordinary polygon gates. |
| [`crates/flowgo-analysis`](crates/flowgo-analysis) | Where the gating engine meets the event cache. A sample's events, including its compensated and unmixed parameters, are read for the engine from the cache one block at a time, and the evaluations of the open samples are kept inside the same memory budget. After a gate or a matrix is edited, only the gates the edit reaches are computed again. Gates, axis scales and matrices are saved in the workspace file through undoable commands (add, change, rename and delete a population, set a scale, store and assign a matrix, apply a tree to a group), and a model in memory follows every command, undo and redo and names the samples to evaluate again. A stored gate names its parameters, so it fits any sample that has them. |
| [`crates/flowgo-wsp`](crates/flowgo-wsp) | Opens the workspaces FlowJo 10 writes (`.wsp`). Reads samples, groups, gating trees, axis scales, the cytometer rescale, compensation and spectral matrices and statistics in one streaming pass, and hands the gates to the gating engine. A table of the table editor becomes a FlowGo table with its columns and its rows, ready to export; a layout's plots and text boxes are read, changed and made new as plain values; every other section is kept whole. The copied FCS keywords, most of a FlowJo workspace, are passed over and stay in the file, so a 137 MB workspace opens in under a second in about 20 MB. FCS files are found again by what is in them, not by path or name, and every part remembers where it came from. Saves for FlowJo: an edited workspace is written back with only the changed elements replaced (a moved gate replaces its `Gate` element and nothing else), in FlowJo's own XML style, and a workspace made in FlowGo is written whole. |
| [`crates/flowgo-table`](crates/flowgo-table) | Statistics tables and their export to Excel (`.xlsx`) and CSV. A table has one row per sample and one column per statistic of a population, with FlowJo's column names, number format and Mean and SD rows, so an export equals FlowJo's cell for cell. Rows are computed and written one sample at a time, so a table of a thousand samples takes the memory of a table of one, and an export file appears complete or not at all. |
| [`crates/flowgo-image`](crates/flowgo-image) | Reads the cell images of a BD FACSDiscover A8: the TIFF that BD CellView Image Extractor writes for each event, with one page per imaging channel. Opening a file reads its page directories only, about 1.5 KB of 194 KB, and a channel's pixels are read when that channel is asked for, so showing a few events of a sample never loads the sample's images. Images in a zip archive are read from it one at a time, without unpacking it. Never panics on bad input. The app links an image to its FCS row by the number in its file name and shows the images of any population (`images.list` and `images.read`, crates/flowgo-app/src/images.rs). |
| [`crates/flowgo-plugin`](crates/flowgo-plugin) | The plugin interface. A plugin is a folder with a `plugin.json` and a Python script, an R script or any program. FlowGo hands it a population's events as CSV, runs it in its own process, and files the values it writes back as new parameters that plot and gate like any other. A crash, an error, a timeout or a malformed result fails that run with the plugin's own message, and FlowGo carries on; a run can be stopped at any time. Python and R bridges (`flowgo_plugin.py`, `flowgo_plugin.R`) read the input, settings and seed and write the results. In the app, "Plugins…" on a population in the gating tree runs one (`embed.run` with `"method": "plugin"`, crates/flowgo-app/src/embed.rs); plugins live in the `plugins` folder of FlowGo's data folder. How to write one: [crates/flowgo-plugin/README.md](crates/flowgo-plugin/README.md). |
| [`crates/flowgo-cluster`](crates/flowgo-cluster) | FlowSOM clustering: a self-organizing map of the events, consensus metaclustering of its nodes and the nodes' minimal spanning tree, with the R package's algorithm and defaults. Seeded, so a run repeats exactly. Events are read from borrowed columns and can be mapped block by block, one `u32` per event; long steps can be cancelled. 1,000,000 events of 10 parameters cluster in about 8 s at the defaults (release build, cloud container). In the app, "FlowSOM…" on a population clusters its events and adds `FlowSOM_metacluster` and `FlowSOM_node` as parameters (`embed.run`). |
| [`crates/flowgo-dimred`](crates/flowgo-dimred) | t-SNE, as FlowJo's tSNE platform runs it by default: exact neighbours from a vantage-point tree, Barnes-Hut gradients and opt-SNE, which stops when the map stops improving. Writes two new parameters, `TSNE_X` and `TSNE_Y`. Settings are FlowJo's (iterations, perplexity, learning rate, opt-SNE), plus a seed: the same events and seed give the same map on any machine and thread count. Downsampling picks events in one pass with no extra memory. 50,000 events map in about 45 seconds on 4 cores. Also UMAP, as umap-learn runs it with FlowJo's UMAP defaults (Euclidean, 15 neighbours, minimum distance 0.5, two components): exact neighbours, the fuzzy graph, a spectral start and 200 or 500 epochs. Writes `UMAP_1`, `UMAP_2` and so on; repeatable for a seed at any thread count. 100,000 events map in about 40 seconds on 4 cores. In the app, "t-SNE…" and "UMAP…" on a population in the gating tree map chosen parameters, on their plot scales, onto new parameters that plot and gate like any other (`embed.run`, crates/flowgo-app/src/embed.rs); events beyond the limit (20,000 by default) are downsampled and left without a value. |
| [`crates/flowgo-layout`](crates/flowgo-layout) | Layout pages, like FlowJo's Layout Editor: plots, histogram overlays and text boxes placed on a page, and their export to PNG, SVG and PDF (lines and text as shapes, sharp at any size; a density plot as one small image of its bins). A text box is drawn as FlowJo draws one: its words on their own lines without wrapping, a box that is never smaller than they need, and a line around it when it has one. A layer holds the binned counts of its population and never events, and the image is drawn and written band by band, so the memory of an export does not grow with the samples, the number of overlays or the resolution. Text is drawn with a built-in font, so a page looks the same on every computer. The app's commands for it are `layouts.*` in `flowgo-app`. A layout is repeated over the samples of a group as a batch (`layouts.batch`), a page per sample or a grid of tiles, one page in memory at a time; a batch to PDF is one file with a page per sample. FlowJo's layouts, with their plots and text boxes, are read from a `.wsp` and written back by the app (see [app/README.md](app/README.md)). |
| [`crates/flowgo-platforms`](crates/flowgo-platforms) | Analysis platforms. Cell cycle: the shares of a population in G0/G1, S and G2/M, fitted to a histogram of DNA content with FlowJo's two models, Watson (pragmatic) and Dean-Jett-Fox, and FlowJo's constraints (where to look for each peak, G2 as a fixed multiple of G1, the same CV for both peaks). Gives each peak's mean, CV and share, the S phase share, the G2/G1 ratio, the fit's RMSD and each phase's curve to draw over the histogram. Works on binned counts, never events. In the app, "Cell cycle…" on a population in the gating tree fits it and draws the phases over its histogram (`platforms.cellcycle`, crates/flowgo-app/src/cellcycle.rs). Checked on histograms built from known shares, with debris and doublets; not yet against FlowJo, since no workspace of Mase's has a cell cycle in it. Proliferation (dye dilution): one log-normal peak per generation at a fixed ratio with one shared CV, with FlowJo's Zero, Ratio and CV constraints, giving each generation's count and share and FlowJo's division, proliferation, expansion and replication indices and percent divided; the statistics match the worked example in FlowJo's documentation, the fit is checked on histograms built from known generations. Kinetics: a statistic of one parameter (median, mean, geometric mean, a percentile or the percent over a threshold) in equal bins of acquisition time, with smoothing and FlowJo's eight statistics of each time range. In the app, "Proliferation…" and "Kinetics…" on a population in the gating tree open a window each (`platforms.proliferation`, `platforms.kinetics`; crates/flowgo-app/src/proliferation.rs and kinetics.rs); time is the time parameter times `$TIMESTEP`, in seconds, and a range is marked by dragging across the curve. Neither is yet compared with FlowJo. |
| [`crates/flowgo-qfacs`](crates/flowgo-qfacs) | qFACS: Quantibrite PE bead calibration to antibodies bound per cell (ABC) and antigens per cell, ported from Mase's Python qFACS (`qfacs/calc.py`, `qfacs/analysis.py`). Bead line log10(gMFI) against log10(PE per bead) with R² and 80-120% recovery; PE per cell; ABC = (PE − same-row no-antibody PE) / F:P; each antibody fitted two ways, isotype-subtracted one-site Bmax·C/(Kd+C) and total binding with a non-specific term (+NS·C), with 95% intervals; antigens = Bmax × valency; the same QC flags. The analysis takes gMFIs and counts from the caller; `read_setup` reads the qFACS setup workbook and `write_results` writes the results workbook with the Python's sheets (Summary, Plots, Method, Fits, Wells, Beads, Samples, Issues), the Wells and Beads sheets as live Excel formulas. Matches the Python on a synthetic plate (committed) and on the Excel v1 Plate 1 example (private, `FLOWGO_QFACS_CASES`) to 1e-6, flags included. |
| [`crates/flowgo-legendplex`](crates/flowgo-legendplex) | LEGENDplex bead-based multiplex immunoassays: Beads A and B gated on log scatter, each bead ID on the classification channel (k-means, dimmest = lowest ID; unverified on real kit files), median reporter (PE) MFI and bead count per analyte; per-analyte standard curves from C1 to C7 (4-fold by default), 5PL kept over 4PL when an F-test prefers it, as BioLegend's software does; limit of detection from the C0 blank (mean + 2 sd); sample concentrations × dilution with flags (<LOD, outside the standards, low bead count, replicate CV, standard recovery); `write_results` writes the results workbook (Summary, Wells, Standards, Curves, Issues, Method). Tested on a synthetic plate only. |

The reader has been checked value for value against the open-source reader
FlowIO on BD FACSDiscover A8 (FCS 3.2, mixed data types), Bio-Rad ZE5
(FCS 3.1, 32-bit integers) and BD LSRFortessa (FCS 3.0, big-endian) files.

The cache holds exactly what the reader decodes, bit for bit: as 32-bit
floats where that is exact (A8 data), and as 64-bit floats otherwise (ZE5
32-bit integers). The benchmark checks this on every run.

Unmixing has been checked against an independent least-squares solver
(numpy) on a ten-plate FACSDiscover A8 experiment: 739 samples, each fitted
with seven spectra over 44 detectors by its own matrix from a workspace in
FlowJo's format. All 5,173 unmixed parameters agree to better than one part
in a billion. FlowJo's own unmixed values have not been compared yet.

The gating engine reproduces every number FlowJo 10.10.1 stored in the
workspaces of four real plates: 1,152 polygon gate counts and 384 geometric
means on 384 samples (two BD FACSDiscover A8 plates and two Bio-Rad ZE5
plates). Rectangle, range, quadrant, ellipse, inverted and boolean gates, and
the statistics other than counts, frequencies and the biexponential geometric
mean, are implemented but not yet checked against FlowJo, because none of
those workspaces contains them. The crate documentation lists each one.

An axis can be linear, logarithmic, FlowJo's biexponential, arcsinh, Logicle
or Hyperlog (the default display of the ZE5's Everest software). The last
four follow their published definitions (Gating-ML 2.0, and Moore and Parks'
Logicle code) and agree with two independent references, the FlowUtils C code
and a 40-digit evaluation, to better than one part in a million million.
Every axis element in those FlowJo workspaces, 26,118 of them (linear,
biexponential and log), is read and written back unchanged. None of the
workspaces gates on a log, arcsinh, Logicle or Hyperlog axis or holds an
arcsinh, Logicle or Hyperlog element, so how FlowJo places gates on those
four scales is not yet checked. The crate documentation says what is assumed.

## The app

| Part | What it does |
|---|---|
| [`crates/flowgo-app`](crates/flowgo-app) | The engine behind the window, with no window in it: one open workspace, its samples, undo and redo, the event cache and the memory budget, behind one command interface (`dispatch`). A sample is stored as its path, its content identity and a few keywords, not as a copy of the file's keywords, and the samples of a plate share one stored parameter list. Also plot frames: the engine counts events into a grid and sends the grid, so a plot costs the interface 256 KiB whatever the size of the file. |
| [`app`](app) | The interface (TypeScript, React) and, in [`app/src-tauri`](app/src-tauri), the desktop shell. Open or create a workspace, add FCS files or folders (also by dropping them on the window), a sample list that only draws the rows on screen, undo and redo from the journal, and a plot surface that paints on a 2D canvas and so needs no graphics card. The shell is thin: one window, one command that passes everything to `flowgo-app`. |
| [`crates/flowgo-update`](crates/flowgo-update) | Updates of FlowGo itself: finds a newer published version, downloads its installer and checks its size and SHA-256. |
| [Assistant](docs/assistant.md) | An AI agent that works the open workspace through FlowGo's own commands: a panel in the app, and a tool server (MCP, on this computer only) for agents such as Hermes Agent, with a local model. Its edits are ordinary edits, on the Undo list; it gets statistics, never events. |

Download the Windows installer from the
[latest release](https://github.com/masonberger4/flowgo/releases/latest). CI
publishes one for every change to the app merged to main, and FlowGo looks
there for a newer version when it starts: the status bar then offers to
download and install it. The check sends nothing but the request itself. The
installer of a pull request is the `FlowGo-windows-installer` artifact of its
`CI` run. It installs for the current user, without administrator rights. The build is
not code-signed yet, so Windows SmartScreen asks before the first run.

To work on the app, see [`app/README.md`](app/README.md). In short, with
Node 22:

```sh
cd app
npm ci
npm run tauri dev      # on Windows: the app, reloading as the interface changes
npm run build && npm test && npm run e2e   # anywhere: unit tests, and browser tests against the real engine
```

## Build and test

Rust is pinned in `rust-toolchain.toml`.

```sh
cargo test --workspace          # unit, dialect, golden and robustness tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

Check real files that are not in the repository:

```sh
FLOWGO_SAMPLE_MANIFEST=/path/to/manifest.csv \
  cargo test --release --test private_samples -- --nocapture
FLOWGO_SAMPLE_DIR=/path/to/folder \
  cargo test --release --test private_samples -- --nocapture
```

Check the gating engine against the counts and statistics FlowJo stored in
its own workspaces (the case file is private data, so it is written outside
the repository):

```sh
python3 -I tools/reference/gating/wsp_cases.py /tmp/cases.json \
  --wsp /path/to/workspace.wsp --manifest /path/to/manifest.csv
FLOWGO_GATE_CASES=/tmp/cases.json \
  cargo test --release -p flowgo-gate --test private_workspaces -- --nocapture
# The same check with every event read from the event cache:
FLOWGO_GATE_CASES=/tmp/cases.json \
  cargo test --release -p flowgo-analysis --test private_workspaces -- --nocapture
```

Open a real FlowJo workspace, find its FCS files in the folders given and
compare every count and statistic with the ones FlowJo stored (only counts
are printed):

```sh
FLOWGO_WSP=/path/to/workspace.wsp FLOWGO_WSP_FCS="/path/to/fcs;/path/to/more" \
  cargo test --release -p flowgo-wsp --test private_workspaces -- --nocapture
# What a workspace holds, in counts, with its read time:
cargo run --release -p flowgo-wsp --example summary -- /path/to/workspace.wsp
# Save it edited and whole, read both back, and leave them in a folder for
# the test above and for opening in FlowJo:
FLOWGO_WSP=/path/to/workspace.wsp FLOWGO_WSP_OUT=/path/to/empty/folder \
  cargo test --release -p flowgo-wsp --test private_save -- --nocapture
```

Check that every axis transform of a FlowJo workspace is read and written
back unchanged:

```sh
python3 -I tools/reference/transforms/wsp_transforms.py /tmp/transforms.json /path/to/workspace.wsp
FLOWGO_TRANSFORM_CASES=/tmp/transforms.json \
  cargo test --release -p flowgo-gate --test private_transforms -- --nocapture
```

Export the tables of a FlowJo workspace and check them against the files
FlowJo exported to Excel, cell by cell. Each entry of `FLOWGO_TABLES` is a
workspace and an export of one of its tables:

```sh
FLOWGO_TABLES="/path/to/workspace.wsp|/path/to/export.xls;/path/to/workspace.wsp|/path/to/other.xls" \
  FLOWGO_WSP_FCS="/path/to/fcs;/path/to/more" \
  cargo test --release -p flowgo-wsp --test private_tables -- --nocapture
```

Compare with the reference reader, value for value (see
[`tools/reference`](tools/reference/README.md)):

```sh
python tools/reference/compare.py --manifest /path/to/manifest.csv
```

Compare unmixing with the reference solver, for every sample of a workspace
that holds a matrix:

```sh
python tools/reference/unmix_reference.py --wsp /path/to/workspace.wsp --fcs-dir /path/to/fcs
```

Benchmark the cache and the memory budget on real files, or on synthetic
ones (`--help` lists the options):

```sh
cargo run --release -p flowgo-bench -- scan --dir /path/to/fcs --cache /path/to/cache --budget 2G
cargo run --release -p flowgo-bench -- synth --out /path/to/fcs --files 100 --events 1000000 --params 30
```

The scan passes when every pass reads the same values. Its last line says
whether the whole process stayed inside the budget, as the operating system
measured it.

Time the workspace file on a drive (one edit, a 10,000-object command, undo,
reopen):

```sh
cargo run --release -p flowgo-journal --example timing -- /path/to/an/empty/folder
```

Fuzz the reader (needs the nightly toolchain and `cargo install cargo-fuzz`):

```sh
cargo run --example fuzz_seeds -- crates/flowgo-fcs/fuzz/corpus/read_fcs
cd crates/flowgo-fcs && cargo +nightly fuzz run read_fcs -- -max_total_time=300 -max_len=16384
```

## Lab data stays out of this repository

FCS files, cell images, FlowJo workspaces and table exports from the lab are private.
`.gitignore` blocks `.fcs`, `.wsp`, `.xls`, `.tiff` and `.flowgo` files everywhere except the
public fixtures in `crates/flowgo-fcs/tests/data/public/`. Do not commit
digests, logs or screenshots made from private files either: keywords can
carry operator names, project names and instrument serial numbers.
