# Cells off the instrument's scale (saturated, clipped): the unmixed dye fails and the live gate keeps them

Measured in December 2026 on eight private A8 plates (44 detectors, one bright stain and a viability dye), engine at pull request 134. Nothing in the app deals with it yet: only controls leave such cells out (auto-compensation.md).

## How to see them
- By the height, not the area. On these files heights (-H, $PnR 65536) pile up at 60,000 to 63,000 (the maximum less the baseline), while the areas of the same pulses spread from about 3 to 12 million, far below their $PnR of 2^31. A test on the area alone misses nearly all of them.
- The scripts used "any fluorescence height at 58,000 or more". The A8's marks (SaturatedChannels, bits in auto-compensation.md) would say the same per detector; the two were not compared.
- A very bright cell clips many detectors at once. Its color then looks flat over the detectors beside the peak, so it no longer looks like the stain (cosine to the stain's row about 0.64 in some wells, against 0.99 for bright cells on scale).

## What goes wrong
- Least squares fits the flat color with whatever rows it has. The viability dye and the autofluorescence rows take it up with opposite signs: the dye reads minus several million although its own detectors look ordinary.
- A dye far below zero is "little dye", so the live gate keeps such a cell whatever its state: 84 to 100% of them in most wells, also where the gate keeps 6 to 30% of the other cells.
- So they pile up in Live. A few percent there put a control's 99th percentile in the millions (percent-positive.md); on one plate they were over half of the live cells in half of the stained wells and decided the medians.
- The value of the stain itself is too low for them, by an unknown factor. A median that falls among them is only a lower limit.

## What was tried, in scripts only
- Weighting the detectors of each cell, clipped ones included: the dye stays far below zero and the gate's answer hardly changes.
- Leaving out each cell's clipped detectors and weighting the others: in some wells a third to a half of them leave the live gate, in others none.
- The dye fitted on the violet detectors below 540 nm alone, and the dye's peak detector over side scatter: for cells on scale both agree with the gate in about 62 to 100% of the cells. For clipped cells they disagree with each other widely. Which is right is open; made-up cells (the light of a bright stained cell added to dye-only cells of known state) would tell.
- Leaving clipped cells out of a control's cut makes percentages usable in part of the wells. Controls that also hold cells in the millions on scale keep their bright tail.
