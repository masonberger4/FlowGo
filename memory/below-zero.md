# Detectors that read below zero: negative stain values in dim cells (raw data check of an unmixed plate)

- Engine: `flowgo_comp::below_zero` (method in the module doc). App: `check_samples` in `comp.rs`, on the same cells and at the same time as the check for light no row explains (unexplained-light.md), so it has the same needs: a spectral matrix, an unstained control and autofluorescence rows.
- The result is `quality.reads_low`, kept with the matrix, with a sentence in the notes and the samples listed on the screen. The assistant gets it as `detectors_below_zero` from unmix_plate and check_plate (there only the samples asked about).
- It reports and corrects nothing. The values are in the files, so another matrix does not help.

## What was seen (eight private plates of a spectral cytometer, 44 detectors)
- On two plates, dim cells in wells that also hold very bright cells of the stain read below zero in the detectors where the stain peaks and the ones beside it. No unstained or dye-only well did.
- Most cells that read low get a stain value under nearly all unstained cells.
- It moves a well's median below zero only when such cells are many: seen from a fifth of the cells up, and not in wells with fewer. No well without the warning had such a median on these two plates.
- The size of the error is not known. Unmixing without the affected detectors was tried as a yardstick: it spreads the stain about eight times wider, which is too wide to tell.
- The cause is not known. An undershoot after a bright event is a guess: the time since the last bright event made little difference on one plate, and doubled the share of low cells right after it in the one well looked at on the other.

## Choices (FlowGo's own), and why
- Debris has to go first (`min_light`): events without light read a little below zero in every detector, and nearly empty wells are full of them. Without this the check warned about empty wells and missed the real ones, because debris in the unstained controls also hid which detectors can be judged.
- Only detectors where at most 0.5% of the unstained cells read zero or less are judged. In the far red, noise alone crosses zero in up to a third of the cells.
- A quarter of the unstained median below zero (`depth`), in 5% of the cells (`min_share`). One sample is enough: no agreement between samples is needed.

## Checked
- The same eight plates: a warning on the two, in 40% and 45% of the wells, all of them stained; none on the six others, where the largest share of low cells was 3.2%. 21 unstained wells that were not controls: none. With the other half of the unstained wells as controls, the same wells but two.
- The limits were set on these plates. Seven plates of two other experiments on the same kind of instrument, held against the same unstained wells: none in 623 wells (a script with the same rule and the engine's cells, not the app).

## Not built
- A check without unstained controls or for compensation; a check of samples given a stored matrix later; a correction; a look at which samples' medians are off.
