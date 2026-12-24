---
paths:
  - "crates/flowgo-dimred/**"
  - "crates/flowgo-cluster/**"
  - "crates/flowgo-platforms/**"
  - "crates/flowgo-plugin/**"
  - "crates/flowgo-image/**"
  - "crates/flowgo-legendplex/**"
  - "crates/flowgo-qfacs/**"
  - "crates/flowgo-app/src/{embed,cellcycle,proliferation,kinetics,images,image_files,image_measure,legendplex,qfacs,derived,keywords,platemap,platemap_read,export,binned,math_fit,math_cellcycle,math_proliferation,math_kinetics}.rs"
  - "crates/flowgo-app/src/assistant/**"
  - "crates/flowgo-app/skills/**"
  - "app/src/ui/{assistant,cellcycle,cells,derived,embed,keywords,legendplex,platforms,qfacs}/**"
---

# Analysis tools and sample data tools

Notes in `memory/`. Read the ones that bear on your task:

- `dimred.md`, `app-embed.md`: t-SNE, UMAP and FlowSOM
- `platforms.md`: cell cycle, proliferation and kinetics, and the math behind their numbers
- `plugins.md`: plugins
- `a8-cell-images.md`: A8 cell images
- `a8-cell-measures.md`: measurements of cells from those images
- `legendplex.md`: LEGENDplex
- `app-qfacs.md`: qFACS
- `qfacs-bead-gates.md`: the automatic gates on the four bead peaks
- `show-math.md`: the math behind a derived value and the qFACS and LEGENDplex numbers
- `app-assistant.md`: the AI assistant
- `assistant-skills.md`: its skills and the tools that do a whole plate step
- `assistant-workspaces.md`: an assistant that opens or makes a workspace, and `$workspace`
- `app-derived-params.md`: derived parameters
- `app-keywords.md`: keyword editing
- `app-plate-map.md`: plate maps, what each well holds
- `app-event-export.md`: FCS and CSV export
