# Derived parameters (PR 47)

- Engine: crates/flowgo-analysis/src/formula.rs (names in [brackets]; FlowJo's function list) and `CacheSource::add_derived`: the column is built 64k events at a time and stored as f32 under ColumnKey::Derived of an FNV-128 hash of the canonical formula plus input fingerprints, so a changed matrix, rescale or formula gives a new column.
- App: crates/flowgo-app/src/derived.rs; workspace-wide kind "derived"; commands derived.list, check, put, remove. Each sample gets the derived parameters whose inputs it has, after file parameters and matrix results; default scale linear min..max (0..262144). Interface: app/src/ui/derived.
- Unverified against FlowJo: non-finite results are stored as 0; FlowJo's formula syntax (its documentation gives none). Not built: derived parameters in .wsp files; the save names the gates that are on one (wsp-unmixed.md).
- The live gate makes one itself for cells off scale (off-scale-cells.md). What it was made of is kept in `DerivedRecord.corrects` as long as the formula is not changed.
- One event's value opens to its math: show-math.md.
