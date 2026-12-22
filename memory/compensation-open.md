# Compensation and unmixing: choices and open points

## FlowGo's choices, unverified against FlowJo
- Absent channels are ignored for compensation matrices; a spectral matrix is refused when a detector is missing.
- Unmixed values are stored as 32-bit floats by default.
- A spectral matrix is applied as ordinary least squares, and a FlowJo weighting other than OLS is applied as OLS with a note. Outputs are named prefix + detector + suffix.
- Matrices built from controls use medians of stained and unstained events and are not promised to equal FlowJo's wizard digit for digit. Autofluorescence is unmixed as an extra row built from unstained cells.
- CacheSource applies the ZE5 x10000 rescale to compensated values after the matrix. The two commute except for rounding. FlowJo applies the rescale as a single-precision multiply (flowjo-gate-rule.md), as `flowgo_fcs::scale::flowjo_value` does.

## Not built
FlowJo spectral weighting other than OLS, per-event weighted unmixing, $COMP and $DFCiTOj keywords, excluding saturated events from control medians, FlowJo's CSV matrix format.

## Where it meets the gating crate
- Compensated and unmixed parameters are ordinary cache columns with `ColumnKey::Derived`, obtained with `Unmixer::columns(cache, file, source)` and named like "Comp-B5 (575)-A" (`Unmixer::output_names`), so a gate reads one like any other column.
- `flowgo_gate::EventMask` and `flowgo_comp::EventMask` have the same bit layout (bit i % 64 of word i / 64); `flowgo_comp::EventMask::from_words(mask.words().to_vec(), mask.len())` converts. Two mask types exist for now.
