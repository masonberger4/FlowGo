# Automatic autofluorescence removal (flowgo_comp::autofluor; PR 15)

- UnstainedEvents; `AfModel::discover` (splits into up to 8 signatures, then merges back while a merge loses under 25% of the unexplained); `AfModel::add_rows_to` and `rows` (signatures as matrix rows); AfUnmixer with `AfFit::Mix` or `AfFit::One` (a fit per cell, stored as derived cache columns); `examples/af_check.rs`.
- Choice: signatures as matrix rows are the default, and the per-cell fit is an option, because matrix rows narrowed the background spread more on the private test data. Defaults: max_signatures 8, min_gain 0.25, min_events 50.
- Time: the search is made on at most 60,000 events at even steps, on all processors, and all events are then grouped around what it found. On 182,308 private events (44 detectors) the signatures matched those of a search on all of them to 13 digits, in 4 s instead of 33 s. The sums are made in parts of a fixed size, so the result does not depend on the number of processors.
- With automatic compensation: `Analysis::unstained_control()` gives the cleaned unstained events and medians; `Analysis::spectral(name, &[], ...)` builds a matrix of fluorochrome rows only, for AfUnmixer; `AfModel::rows()` can be passed in as extra rows.
- The compensation screen uses the matrix rows only (comp-screen.md).
- Open: no weighting other than the matrix's own weights. FlowJo has no per-cell removal to compare with.

## Lessons
- Signatures per cell type were measured and not built. Private plates, 21 cell lines with two unstained wells each; the matrix kept the same stain rows, and only the autofluorescence rows changed: all lines' wells together, or the two wells of the line itself. On dye-only wells of the same line from seven other plates, the line's own rows made the main stain wider for 15 of 21 lines (median spread 2,436 against 2,082) and its median no closer to zero (698 against 589). With one well per line it was worse too. Unstained wells of every cell type in one matrix is the better advice.
- Per-cell matching to one signature (AutoSpectral, bioRxiv 10.1101/2025.10.27.684855) did worse than matrix rows where autofluorescence is a mix of several components.
- A search that stops at the first weak split missed a signature; splitting first and then merging found it.
