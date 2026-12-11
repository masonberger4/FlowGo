"""Gates made-up events with FlowKit, an independent Gating-ML 2.0 reader,
using a document FlowGo wrote, and checks the result against the gates'
definitions in data units.

    FLOWGO_GATINGML_OUT=/tmp/flowgo.xml cargo test -p flowgo-wsp --test gatingml
    python tools/reference/gatingml/flowkit_check.py /tmp/flowgo.xml

The document is the round-trip tree of crates/flowgo-wsp/tests/gatingml.rs:
a polygon on two linear axes, a rectangle with open ends on a compensated
biexponential (written as Logicle) and log axis, a range on a Logicle axis,
an ellipse and NOT and AND gates. Checked with FlowKit 1.3.2.
"""

import sys

import flowkit as fk
import numpy as np
import pandas as pd


def inside(points, vertices):
    """Even-odd test, as in the Gating-ML specification."""
    x, y = points[:, 0], points[:, 1]
    result = np.zeros(len(points), dtype=bool)
    vx, vy = np.asarray(vertices, dtype=float).T
    for i in range(len(vx)):
        j = i - 1
        crosses = (vy[i] > y) != (vy[j] > y)
        at = (vx[j] - vx[i]) * (y - vy[i]) / (vy[j] - vy[i] + (vy[j] == vy[i])) + vx[i]
        result ^= crosses & (x < at)
    return result


def main(path):
    strategy = fk.parse_gating_xml(path)
    rng = np.random.default_rng(1)
    n = 200_000
    fl1 = rng.uniform(-2000, 200_000, n)
    fl2 = rng.uniform(1, 90_000, n)
    columns = {
        "FSC-A": rng.uniform(-200, 262_144, n),
        "SSC-A": rng.uniform(0, 262_144, n),
        # Spillover of the document's matrix: FL1 into FL2 0.125, FL2 into FL1 0.03.
        "FL1-A": fl1 + 0.03 * fl2,
        "FL2-A": fl2 + 0.125 * fl1,
        "FL3-A": rng.uniform(-100, 262_144, n),
    }
    result = strategy.gate_sample(fk.Sample(pd.DataFrame(columns), sample_id="made-up"))

    def gate(name, *path):
        return result.get_gate_membership(name, gate_path=("root",) + path)

    cells = gate("Cells")
    fsc_ssc = np.c_[columns["FSC-A"], columns["SSC-A"]]
    polygon = [[20000, 5000], [200000, 8000], [180000, 150000], [30000, 100000]]
    fl3 = columns["FL3-A"]
    checks = {
        "Cells (polygon, linear axes)": (cells, inside(fsc_ssc, polygon)),
        "FL1+ FL2- (rectangle, compensated, Logicle and log)": (
            gate("FL1__FL2-", "Cells"),
            cells & (fl1 >= -50) & (fl2 < 1000),
        ),
        "FL3 range (range, Logicle)": (gate("FL3_range", "Cells"), cells & (fl3 >= 100) & (fl3 <= 5000)),
        "Not bright (NOT)": (gate("Not_bright", "Cells"), cells & ~gate("FL1_bright", "Cells")),
        "Both (AND)": (
            gate("Both", "Cells"),
            cells & gate("FL1_bright", "Cells") & gate("FL3_range", "Cells"),
        ),
    }
    failed = False
    for name, (got, expected) in checks.items():
        differ = int((got != expected).sum())
        print(f"{name}: FlowKit {int(got.sum())}, expected {int(expected.sum())}, differ {differ}")
        failed |= differ > 0
    print(f"Blob (ellipse): FlowKit {int(gate('Blob', 'Cells').sum())}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
