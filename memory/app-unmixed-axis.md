# Default axis of an unmixed dye (biexponential, width around zero)

`Session::unmixed_specs` in crates/flowgo-app/src/analysis.rs, with `straight_part` and `around_zero` in fit.rs. For the results of a spectral matrix only. A compensated detector keeps the detector's axis, as FlowJo shows it. FlowGo's own rule; what FlowJo gives an unmixed parameter is unverified.

## Why
- Unmixed cells without the dye lie around zero with a spread that depends on the matrix and the cells. An axis is about straight up to some value c and then logarithmic. A bell of values around zero with standard deviation s has one peak on it when c is at least s, and two peaks with a dip at zero when c is smaller. The A8's usual axis (five decades to ten million, width basis -100) has c near 5,000, and unmixed cells often spread by 10,000 or more.

## The rule
- The top and the width basis are the detector's. The positive decades are lowered until c is 1.5 deviations: one decade less makes c ten times as large. Never narrower than the detector's axis, at most ten times wider, because past that dim cells are no longer told from unstained ones.
- The deviation is where 68% of the values between zero and 30 times the detector's c below it lie. Values further down are cells that another stain has driven off the instrument's range. It needs 50 such values, and 2% of the events.
- Eight samples from all over the plate are read, and the widest sets the axis for the plate, since neighbouring wells often hold the same cells. The first four alone missed wells on private plates.
- Kept per set of files and matrix (`unmixed_scales`), so another matrix or more samples on the plate give a new default. Nothing is stored until a gate is drawn, and a stored axis never changes, so gates already made do not move.

## Checked
- Private unmixed plates of an A8, single cells of each well: the share of wells with a dip near zero fell from about 2 in 5 to 1 in 6 on the viability dye, and from about 1 in 4 to 1 in 20 on the stain. The rest are wider than the limit, or hold two real groups.
- Not measured: whether dim positive cells are harder to see. On a wider axis they lie closer to zero.
- Autofluorescence results often stay in two groups: their amounts lie far from zero on both sides.
