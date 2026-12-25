# Compensation screen (PR 22, PR 24)

- Engine: crates/flowgo-app/src/comp.rs; commands comp.channels, run, apply, assign, remove, list, get. comp.apply is one journal command: it stores the matrix under flowgo-analysis MATRIX_KIND and SAMPLE_MATRIX_KIND plus kind comp.setup (JSON: controls and uses). Any matrix in the model shows in the screen's list.
- Interface: app/src/ui/comp/*, app/src/state/comp.ts, app/src/styles/comp.css.
- A sample that has a matrix gets its compensated parameters (Comp-...) after the file's own in scales.list, plot.frame, stats.compute and the gate commands, so gates on compensated parameters, also from a FlowJo workspace, are counted (crates/flowgo-app/tests/comp.rs).
- One step (`PlatePanel.tsx`, `CompStore.unmix`): "Build and apply" sends the controls as listed, never the map's name, so a control the person took out of the list stays out. With an empty list it takes what comp.propose gives first.
- With a plate map that says what the wells were stained with, the list fills by itself when the screen opens empty, and the texts FlowGo cannot read are asked about (map-controls.md). "Build and apply" on an empty list only fills it then, as with the cells. Wells taken out stay out when an answer is given (`CompState.rejected`).
- A control from a map or the names carries `why`. Choosing another plate or map replaces those and keeps the ones picked by hand; keeping the list as a map marks its wells as the map's, so the next plate's wells take their place.
- "What the cells show" (suggest-controls.md) fills the list and stops there. Controls of one color keep it in `ControlDraft.color`, so that one name can be given to all.
- The samples are all, the selection, a plate or a group (`plateSources` of the heat map). Some instruments give every plate one name, so groups matter. A map over more than one plate is refused with a note, and no control is taken.
- Choices (FlowGo's own): a matrix built for a plate or group carries its name; deleting a map asks first, since undo does not cover it; grades are shown for stored matrices too.
- A matrix that would take away parameters gates use is held and asked about first (`LostGates.tsx`, `CompState.asking`; gate-journal.md).
- Not built: per-cell autofluorescence fit in the screen; editing coefficients.
- The preview shows one line per stain with its grade (`.comp-stain-quality`) and the engine's notes as banners. Grades, pooling and comp.unmix: unmix-plate.md.
