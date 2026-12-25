# Unmix a plate in one step: control grades, pooled controls, control maps (PR 91)

- Engine: `flowgo_comp::quality`. `pool` grades every stained control, pools the controls of one stain (same label, case ignored) and grades the stain; `rows` gives each matrix row's nearest row and spread factor; `background` unmixes the unstained controls. `comp.run` builds from the pooled stains, so several wells of one stain make one row.
- App: `crates/flowgo-app/src/controlmap.rs`. Commands comp.propose, comp.unmix, comp.maps, comp.map_save, comp.map_remove; tools propose_controls and unmix_plate. `comp.unmix` is one journal step (it ends in `comp_apply`).
- Quality is stored with the matrix: `Setup.quality` under SETUP_KIND, returned by comp.get. The screen passes the preview's quality along at apply.
- The samples themselves are checked for light no row explains (unexplained-light.md) and for detectors that read below zero (below-zero.md).
- Control maps are by well and live in `<data_dir>/control-maps.json`, not in a workspace. A map covers the wells of the plate being unmixed only: a control on another plate is used but not kept in the map, and the reply says so. Wells are matched without regard to case or a leading zero.
- comp.propose reads no events unless asked to look at the cells (suggest-controls.md): a map by well, else the plate map (map-controls.md), else names ("Unstained" and the like; a stain when the name holds exactly one of the stain names the instrument wrote for its detectors).

## Choices (FlowGo's own; FlowJo publishes no grading)
- Good: stain index at least 20 and at least 100 stained events. Poor: index under 10 or under 50 events. Weak: between.
- Two controls agree at cosine 0.97 or more. The control with the most partners anchors the set. Poor controls count as partners, and can be the anchor, only while no two better ones agree; of the agreeing ones only those of the best grade are averaged, weighted by stained events. Poor controls are never averaged. With no two in agreement the best is used alone and the stain is at most weak. With autofluorescence rows the comparison is made beyond the glow, and a stain gives up a colour it shares with a dye: dyed-controls.md.
- The limits were set on a private single-colour plate set with dozens of wells of one stain: signatures of wells above index 20 agreed closely, those between 10 and 20 less, those under 10 not. They are not checked on a multi-colour panel or on beads.
- Spread factor: sqrt of `inverse(M Mt)[k][k] * (M Mt)[k][k]` (variance inflation). A note is written from 2.
- A weak or poor control does not stop the step. The notes say it in a sentence. A stain named after a known dye whose controls have another colour gets no row: wrong-color.md.

## On the screen
- "Build and apply" calls comp.unmix; "Samples to unmix" and "Take controls from" (`ui/comp/PlatePanel.tsx`) pick the plate and the map. Details: comp-screen.md.

## Lessons
- A stain index alone does not catch a well that glows in the wrong place: one such well had a high index and few events. Agreement with the stain's other controls does.
- A viability dye that live cells take up dimly cannot be told from the unstained control by brightness, and leaving it out widens the main stain several times over on wells that carry it. The background figures do not show this, because they come from unstained controls. It is now found by color: dim-stain.md.

## Not built
- Held-out background figures. Autofluorescence per cell type gave no gain: autofluorescence.md. Saturated events: auto-compensation.md.
- Reading the controls once. They are read three times (analysis, autofluorescence, background), but that is not where the time goes: with 98 controls of 44 detectors, 42 of them unstained, 28 of 34 s went to the autofluorescence search. With the search shared out and made on a part of the events (autofluorescence.md) the step took 10 s for 138 controls (4-core cloud container, release build, files read before).
