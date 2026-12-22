# Automatic autofluorescence removal (flowgo_comp::autofluor; PR 15)

- UnstainedEvents; `AfModel::discover` (splits into up to 8 signatures, then merges back while a merge loses under 25% of the unexplained); `AfModel::add_rows_to` and `rows` (signatures as matrix rows); AfUnmixer with `AfFit::Mix` or `AfFit::One` (a fit per cell, stored as derived cache columns); `examples/af_check.rs`.
- Choice: signatures as matrix rows are the default, and the per-cell fit is an option, because matrix rows narrowed the background spread more on the private test data. Defaults: max_signatures 8, min_gain 0.25, min_events 50.
- With automatic compensation: `Analysis::unstained_control()` gives the cleaned unstained events and medians; `Analysis::spectral(name, &[], ...)` builds a matrix of fluorochrome rows only, for AfUnmixer; `AfModel::rows()` can be passed in as extra rows.
- The compensation screen uses the matrix rows only (comp-screen.md).
- Open: no weighting other than the matrix's own weights. FlowJo has no per-cell removal to compare with.

## Lessons
- Per-cell matching to one signature (AutoSpectral, bioRxiv 10.1101/2025.10.27.684855) did worse than matrix rows where autofluorescence is a mix of several components.
- A search that stops at the first weak split missed a signature; splitting first and then merging found it.
