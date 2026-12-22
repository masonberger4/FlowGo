# Saving workspaces for FlowJo (crates/flowgo-wsp/src/save.rs; PR 16)

- save (a diff by span that replaces only the changed elements), write_new (a whole workspace from the model), audit (writes every element and compares it with the file) and edits. Text format: flowjo-wsp-text.md.
- Tests: `cargo test -p flowgo-wsp --test save`. The made-up workspace is `tests/data/synthetic.xml`; it is .xml because .wsp is git-ignored.
- Private check: `FLOWGO_WSP=<wsp> [FLOWGO_WSP_OUT=<folder>] cargo test --release -p flowgo-wsp --test private_save -- --nocapture`, then private_workspaces (wsp-importer.md) on the two files it writes.
- A save with no edits is identical to the source; moving one gate corner changes 3 bytes.
- FlowJo opens both an edited copy and a workspace written whole, without warnings, with matching counts and statistics, and computes an added statistic itself. That covered polygon gates only.
- Not yet opened in FlowJo: rectangle, ellipse and boolean gates and matrices written by FlowGo. Ellipse foci written as gating:vertex follow CytoML and FlowKit from recollection, not a fetched source.
- Open: a population moved to another parent, and a workspace written whole, get FlowJo's default plot settings, because the Graph element is not in the model. save does not change modDate. CurlyQuad gates are kept by save but dropped by write_new.
