# Axis scales in crates/flowgo-gate (PR 7)

- `src/transform.rs` (LogScale, ArcsinhScale, Logicle, Hyperlog and their settings), `src/axis.rs` (AxisSettings with from_wsp, to_wsp and scale(); `Scales::from_settings`), `Scale::position`, `value_at`, `settings`, and `GateError::UnsupportedScale` for any other element, such as miltenyi.
- AxisSettings is a Copy enum of plain f64 settings, and `scale()` rebuilds an equal Scale. Two scales are == exactly when their settings are equal, which `GatingTree::update` relies on.
- Reference tools in `tools/reference/transforms/`: make_transform_vectors.py (needs FlowUtils 1.2.2 and mpmath) and wsp_transforms.py (private case file, refused inside the repository).
- Private check: `python3 -I tools/reference/transforms/wsp_transforms.py /tmp/transforms.json <wsp...>`, then `FLOWGO_TRANSFORM_CASES=/tmp/transforms.json cargo test --release -p flowgo-gate --test private_transforms -- --nocapture`.
- 1,063 reference values over 26 scales: worst position error 2.8e-16.
- Not built: the Miltenyi scale.

## Unverified against FlowJo
- Gate bins on log, arcsinh, Logicle and Hyperlog axes round the position like the linear scale.
- A logicle element is read as the exact Logicle; `LogicleSettings::as_flowjo_biex` gives the CytoML reading instead.
- hyperlog and fasinh attribute names follow Gating-ML and the open readers. Statistics on these scales use plain definitions.
