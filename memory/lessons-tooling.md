# Lessons: tooling and environment

## Python
- `python3 -I` leaves the script's own folder off sys.path and hides ~/.local packages, where pip installs; add the folder in the script, or use `python3 -P`. fcsparser 0.2.8 needs the package "six" installed separately.
- /usr/bin/time may be missing in a container; measure peak memory with resource.getrusage(RUSAGE_CHILDREN).
- A scripted text replace silently misses after cargo fmt has reflowed the code. Assert that the old text is present before replacing.

## Rust
- serde_json's default number parsing can be one unit in the last place off. Enable its float_roundtrip feature wherever exact values matter.
- clippy's MSRV is 1.85, so u64::is_multiple_of fails lint; use %.
- On a fresh Windows CI machine the first start of Python can take over 20 s. A test with a time limit starts its clock once the process has said something, not when it is asked for.
- Growing the crate-private Binner in flowgo-gate tripped clippy's large_enum_variant on Step in tree.rs. Boxing the Scale inside the new arm fixed it.
- calamine 0.26 does not compile against the zip crate the lock file resolves to; calamine 0.40 does.
- rust_xlsxwriter: call set_default_format before a sheet is added; a sheet from new_worksheet_with_constant_memory does not pick it up, add_worksheet_with_constant_memory does. With constant_memory every new sheet makes a temporary file and panics if it cannot; Workbook::set_tempdir turns that into an error.
- A kill test needs no helper binary: the test re-runs its own executable (std::env::current_exe) and an environment variable turns a normally empty test into the writer. Check that a crash test can fail.

## Tauri and Node
- On Ubuntu the shell needs libwebkit2gtk-4.1-dev, libxdo-dev, libayatana-appindicator3-dev and librsvg2-dev; it then runs under Xvfb with WEBKIT_DISABLE_COMPOSITING_MODE=1 and WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1. xdotool clicks and ImageMagick import capture the window.
- A debug build of a Tauri app loads the dev server URL, not the packed interface. Add `--features tauri/custom-protocol` to run it alone.
- A Node script outside a project cannot import a global playwright as an ES module. Use a .cjs script with NODE_PATH=$(npm root -g).
- Prettier is not enforced and most app files are not Prettier-clean, so running it over an existing file makes unrelated changes; format only new files.

## Git and CI
- In .gitattributes a later "* text=auto" line overrides an earlier "*.fcs binary" line. Put the binary rule last.
- A check_suite.completed event can arrive for an older head after a new push. Compare its head_sha with the pull request's current head before merging.
- A CI job that ends in seconds with no steps never started; it is not a test failure. Read its annotation.
- A cloud container may not be able to download a CI artifact such as the installer (blob.core.windows.net can be blocked), so a person has to try the installer.
- GitHub refuses a review request to the pull request's own author (422).
- The browser job sometimes fails at `npx playwright install --with-deps chromium` when apt finds no font packages; a re-run passes.

## Reference sources
- The Gating-ML 2.0 PDF at flowcyt.sourceforge.net may return 404. The formulas are in flowCore's hyperlogtGml2 and logicletGml2 help pages and in FlowUtils' logicle.c.
- On the Windows CI job a test could not delete an .xlsx it had just written and closed (os error 32), twice in a row (PR 100). FlowGo and its libraries open files so that they can be deleted, so another program had it, probably the virus scanner (not confirmed). Write to a new name instead of deleting, and let cleanup at the end of a test fail quietly.
