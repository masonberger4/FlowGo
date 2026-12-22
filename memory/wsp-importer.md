# FlowJo workspace reader (crates/flowgo-wsp; PR 10)

- No XML library (own streaming reader in `src/xml.rs`) and no unsafe. read, read_file and read_with give Workspace { attributes, cytometers, matrices, groups, samples, sections, notes }. A PopulationNode holds a PopulationKind (Gate, Not, And, Or, Other) and FlowJo's stored count; a StatisticDef holds FlowJo's stored value.
- `Binder::bind(sample, parameter names)` gives a Binding (scales, tree, population ids, statistics) for flowgo-gate.
- relink and link with FileIdentity match samples to FCS files by $FIL, $TOT, $DATE, $BTIM, $ETIM, $CYT, plate and well, never by path.
- `rewrite(source, len, edits, out)` copies the file with spans replaced; read_keywords reads a sample's keywords on request; `Workspace::tables()` and `layouts()` are views over kept XML nodes.
- Tests: `cargo test -p flowgo-wsp` (synthetic workspace only). Counts-only summary: `cargo run --release -p flowgo-wsp --example summary -- <wsp>`.
- Private check: `FLOWGO_WSP=<wsp> FLOWGO_WSP_FCS="<folder>;<folder>" [FLOWGO_WSP_EXPECTED=<csv>] cargo test --release -p flowgo-wsp --test private_workspaces -- --nocapture`.
- Measured (measure again before reuse): a 137 MB workspace is read in 0.63 s with a 20 MB process peak. Rewriting with no edits gives an identical file.
- `private_workspaces` holds statistics to 1e-6; the exact comparison is in flowgo-gate's private check (gating-engine.md).
- Not verified against FlowJo: ellipse, quadrant and inverted gates, NOT, AND and OR nodes and the path format of their Dependent names. CurlyQuad gates are kept but not evaluated. Namespaces are not resolved; elements are matched by local name.
- Saving: wsp-save.md. Element layout: flowjo-wsp-format.md. Not built: a fuzz target for the reader.
