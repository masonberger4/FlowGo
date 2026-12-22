# Layouts screen (PR 28) and batch layouts (PR 30)

- app/src/state/layouts.ts (LayoutStore), app/src/ui/layouts/, app/src/styles/layouts.css; tests app/tests/layouts.test.ts and app/e2e/layouts.spec.ts.
- The page is an img of layouts.render at scale 2 with a box per item; a drag or corner resize sends one layouts.update on pointer up; item ids are chosen by the interface (highest + 1); a text item's y is its baseline.
- Choices: a new plot is a 216 point histogram overlay of the selected samples (up to 12) on the first parameter; eight fixed layer colours; dpi 72, 150, 300, 600; fields store on blur or Enter, so one edit is one undo step.
- Not built: gates on layout plots, arrow-key nudging, page size editing.

## Batch over a group
- layouts.batch { id, group, path, dpi?, arrange pages|grid, columns? }; layouts.render takes an optional sample; Layer has an optional control flag.
- On each sample's page every non-control layer shows that sample with the population of the same name path; a sample lacking it loses that layer and gets a warning. Pages: one image per sample named <stem>-<n>-<sample>. Grid: tiles cut to the items' extent, split into further images at the 30,000 pixel limit. One page or sheet is in memory at a time.
- Choices: group and arrangement are not stored in the layout; text items are not substituted per sample. Not built: iteration by keyword value.
