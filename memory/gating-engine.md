# Gating and statistics engine (crates/flowgo-gate; PR 5)

- Scale and Scales, Gate (polygon, rectangle, range, quadrants, ellipse, inverted), GatingTree of Population definitions with a stable PopulationId and a Rule (Gate, Not, And, Or), the EventSource trait with in-memory Columns, `GatingTree::evaluate` giving an Evaluation (one bit per event per population, plus counts), `Evaluation::statistics`.
- `flowgo_fcs::scale::flowjo_value` is FlowJo's single-precision rescale.
- The FlowJo rule it implements: flowjo-gate-rule.md. Reference of the rule in Python: `tools/reference/gating/flowjo_gate.py`. `make_test_vectors.py` writes the test vectors; `wsp_cases.py` turns a .wsp into a private case file and refuses to write it inside the repository.
- Private check: `python3 -I tools/reference/gating/wsp_cases.py /tmp/cases.json --wsp <wsp> --manifest <csv>` (or `--fcs-dir <folder>`), then `FLOWGO_GATE_CASES=/tmp/cases.json cargo test --release -p flowgo-gate --test private_workspaces -- --nocapture`. Every polygon gate count and geometric mean in the private FlowJo 10.10.1 workspaces is reproduced.
- Measured (one thread, synthetic data; measure again before reuse): 1,000,000 events through 3 nested polygon gates in 29 to 44 ms, 6 statistics in 11 to 15 ms.
- FlowJo's "Freq. of Parent" equals 100 * count / parent count.
- Later: log, arcsinh, Logicle and Hyperlog scales (axis-transforms.md); incremental updates and byte encoding (gating-analysis.md); single-precision biex geometric mean (flowjo-geomean-rule.md). Unverified choices for other gate types: flowjo-gate-docs.md.
