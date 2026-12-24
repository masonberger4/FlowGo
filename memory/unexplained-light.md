# Light no row of the matrix explains: a dye without a control (residual check of an unmixed plate)

- Engine: `flowgo_comp::leftover` (method in the module doc), on the same footing as the dim-stain search (`carried::Reference`). `auto::cells_of` reads the samples: at most 20,000 events of each in 20 pieces, off-scale events out, the scatter gate on, 5,000 cells kept.
- App: `comp.run` takes `samples`, the samples the matrix is for, and only looks at them. `comp.unmix`, apply_compensation and the screen pass them; preview_compensation does not. The result is `quality.unexplained` and `quality.samples_checked`, kept with the matrix, and the first sentence of the notes.
- Needs a spectral matrix, an unstained control and autofluorescence rows. Otherwise the notes say it was not checked. Not run by `comp.assign`.

## Why it is a count over the plate
- One sample says little: unstained wells that were not among the controls often have leftover light of their own (6 to 8 of 21 on a private set, a tenth of their light), each in its own direction. A dye has the same direction in every well.
- So at least 3 samples and a quarter of those looked at must agree (cosine 0.97). A dye in fewer wells than that is not reported.

## What is set aside (choices, FlowGo's own)
- Leftovers whose strongest detector reads *low*. On two plates with very bright wells the detectors where the stain peaks fell below zero in dim cells (seen in the raw values, so not from unmixing), in 33% and 56% of the wells alike. That is light missing, not light added. Its cause is not known; an undershoot after a bright event is a guess.
- Noise of a bright stain: it grows with the stain, goes both ways, and is small beside it. Hence the limits on `min_light` (0.03) and `one_sided` (1.25). A made-up plate found this, not the private set. `one_sided` compares how far events lie, summed, and not how many there are: counted, it hid the main stain itself on a plate where many dim cells read low.

## Checked
- Eight private plates, three matrices each: all rows, the live/dead dye's row left out, the main stain's row left out. No warning in the 8 complete ones and one in all 16 others, in 40% to 86% of the wells. The largest agreeing group in a complete one was 19%, or 11% when only leftovers that read high count. On two plates whose main stain has a poor row without the dye, the leftover found was the main stain's.
- 21 unstained wells of other plates than the controls: no warning.
- Adds a few seconds at most for 96 wells of 10,000 events.

## Traps and not built
- A dye whose colour is close to the glow can leave its strongest mark as a detector that reads low, and is then missed (seen on a made-up plate with six detectors).
- The detector named is where most is *left*, not where the dye peaks.
- Cells of a kind the unstained controls lack give the same warning; the sentence says so.
- Not built: a warning about detectors that read low, a guess at the dye's name, a look at samples given a stored matrix later.
