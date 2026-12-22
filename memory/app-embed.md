# t-SNE, UMAP and FlowSOM in the app (PR 55)

- crates/flowgo-app/src/embed.rs; commands embed.run, list, remove, status, cancel. Each run is a workspace object of kind "embedding" (per sample, undoable) holding settings and seed. Its values are event-cache columns keyed by spec, input fingerprints and input scales, recomputed deterministically when missing.
- Outputs come after the derived parameters: TSNE_X/Y, UMAP_n, FlowSOM_metacluster and FlowSOM_node, with an _2 suffix for repeat runs. Events not in a run are NaN. Inputs are read as scale positions (0 to 1).
- Defaults: t-SNE and UMAP downsample to 20,000 events; FlowSOM uses every event of the population, a 10x10 grid and 10 metaclusters.
- Interface: gating tree population menu; app/src/state/embed.ts, app/src/ui/embed/Embed.tsx.
- Not built or unverified: gate edits upstream do not re-run a run; runs are not in .wsp files; output names unchecked against FlowJo; run memory is not charged to the memory budget. Engines: dimred.md.
