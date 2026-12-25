# Unmixed data through a .wsp file (matrix, dye names, axes, counts)

Code: `as_flowjos`, `named_first` and `shown_axes` in crates/flowgo-app/src/flowjo/export.rs; `write_matrix` and `read_matrix` in crates/flowgo-comp/src/flowjo.rs. Tests: `unmixed_data_goes_to_flowjo_and_comes_back` in crates/flowgo-app/tests/unmix_plate.rs. Private check: `FLOWGO_FCS_DIR=<folder> [FLOWGO_PICK=<part of the names>] [FLOWGO_WSP_OUT=<wsp>] cargo test --release -p flowgo-app --test private_unmixed -- --nocapture`.

## What is written
- What a result measures ("PE") goes on the matrix's `data-type:parameter` as `flowgoLabel`, an attribute of FlowGo's own. FlowJo has no known place for it. A matrix without labels, such as FlowJo's, never gets one, so an unchanged FlowJo file stays identical.
- A matrix made in FlowGo gets `weightOptAlgorithmType="OLS"` (spectral only), `version`, `status` and a `transforms:id` made from its content, so that a second save gives the same file. One that came from a file keeps its own attributes.
- The detectors the results are named after come first in every row. FlowKit 1.3.2 refuses a spectral matrix in any other order, and one without `weightOptAlgorithmType`. That FlowJo needs either is unverified.
- Every axis is written as FlowGo shows it, the fitted defaults included (unmixed dyes, A8 scatter): FlowJo's gate counts depend on the axis (flowjo-gate-rule.md). They come back as stored axes.
- Not written: derived parameters and results of t-SNE, UMAP and FlowSOM. A gate on one is written and named in the save's notes; a gate on a dye corrected for cells off scale goes on the unmixed dye instead (off-scale-cells.md). The controls and quality figures of a matrix stay in the .flowgo file only.

## Checked
- A private unmixed plate of 96 A8 files with 768 gates, one on each unmixed result among them: every count, median, label and axis came back the same.
- FlowKit reads the file and unmixes it to the same medians within 4e-8 (48 medians, 8 files).
- FlowKit's gate counts cannot be compared on unmixed results: it drops the `Comp-` prefix and uses the raw detector's axis, and it does not use FlowJo's 256-step grid.
- Not opened in FlowJo yet.
