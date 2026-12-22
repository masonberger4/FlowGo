# Compensation and spectral unmixing (crates/flowgo-comp; PR 4)

- SpilloverMatrix, Output, Unmixer, EventMask; modules controls, flowjo, keyword. Reference tool: `tools/reference/unmix_reference.py`.
- Derived columns are keyed by a SHA-256 of the output's coefficients, input parameter indexes and value type (`ColumnKey::Derived`), so an edited matrix is rebuilt and untouched outputs are reused. Built in one pass straight from the FCS file; raw detectors are not copied into the cache. Computed in f64, stored f32 by default, f64 optional.
- Check: `python tools/reference/unmix_reference.py --wsp WORKSPACE.wsp --fcs-dir FOLDER [--narrow]`. Results agree with numpy.linalg.lstsq within 1e-9 on private A8 data.
- Measured (4-core cloud container; measure again before reuse): synthetic 5M events, 28 detectors, 10 outputs take 1.5 s on first request, 0.5 s reused.

## FlowJo documentation
- FlowJo does not state how its compensation wizard computes a matrix, nor the names of its spectral algorithms. https://docs.flowjo.com/flowjo/experiment-based-platforms/plat-comp-overview/spectral-compensation/ says: spectral compensation since v10.6, needs more detectors than fluorochromes, "Optimize Weights" adjusts weights, SpectralFX since v10.10 for some BD cytometers.
- https://flowjo.com/docs/flowjo10/experiment-based-platforms/plat-comp-overview/plat-comp-matrixfile says: matrix files are XML; channels not listed are treated as uncompensated; listed channels absent from a sample are ignored; names must match $PnN exactly.

Open points: compensation-open.md. Built on this crate: auto-compensation.md, autofluorescence.md.
