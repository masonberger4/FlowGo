#!/usr/bin/env python3
"""Writes the test vectors for FlowGo's log, arcsinh, Logicle and Hyperlog scales.

Two references that share no code with FlowGo, or with each other:

* mpmath evaluates the Gating-ML 2.0 definitions with 40 digits and finds
  each position by bisection. These are the values the Rust tests compare to.
* FlowUtils (the C code behind FlowKit, taken from Moore and Parks' published
  Logicle and Hyperlog code) computes the same positions in double precision.
  The script fails if the two disagree by more than 1e-10, and stores both.

Nothing in the vectors is lab data.

    python3 tools/reference/transforms/make_transform_vectors.py \
        crates/flowgo-gate/tests/data/transform_vectors.json
"""

import json
import sys

import flowutils
import numpy as np
from mpmath import mp, mpf

mp.dps = 40
LN10 = mp.log(10)


def bisect(function, lo, hi):
    """Root of an increasing function between lo and hi, to 40 digits."""
    lo, hi = mpf(lo), mpf(hi)
    for _ in range(160):
        middle = (lo + hi) / 2
        if function(middle) < 0:
            lo = middle
        else:
            hi = middle
    return (lo + hi) / 2


def logicle_curve(t, w, m, a):
    """Gating-ML 2.0 logicle: the data value at a position at or above x1."""
    t, w, m, a = mpf(t), mpf(w), mpf(m), mpf(a)
    width = w / (m + a)
    x2 = a / (m + a)
    x1 = x2 + width
    x0 = x2 + 2 * width
    b = (m + a) * LN10
    if width == 0:
        d = b
    else:
        d = bisect(lambda d: 2 * (mp.log(d) - mp.log(b)) + width * (d + b), mpf(10) ** -30, b)
    c_a = mp.exp(x0 * (b + d))
    f_a = mp.exp(b * x1) - c_a / mp.exp(d * x1)
    a_coef = t / (mp.exp(b) - f_a - c_a / mp.exp(d))
    c = c_a * a_coef
    f = f_a * a_coef
    return x1, lambda y: a_coef * mp.exp(b * y) - c * mp.exp(-d * y) - f


def hyperlog_curve(t, w, m, a):
    """Gating-ML 2.0 hyperlog: the data value at a position at or above x1."""
    t, w, m, a = mpf(t), mpf(w), mpf(m), mpf(a)
    width = w / (m + a)
    x2 = a / (m + a)
    x1 = x2 + width
    x0 = x2 + 2 * width
    b = (m + a) * LN10
    e0 = mp.exp(b * x0)
    c_a = e0 / width
    f_a = mp.exp(b * x1) + c_a * x1
    a_coef = t / (mp.exp(b) + c_a - f_a)
    c = c_a * a_coef
    f = f_a * a_coef
    return x1, lambda y: a_coef * mp.exp(b * y) + c * y - f


def mirrored(x1, upper):
    """Both directions of a curve that is odd around the position x1."""

    def value_at(position):
        position = mpf(position)
        if position < x1:
            return -upper(2 * x1 - position)
        return upper(position)

    def position(value):
        value = mpf(value)
        if value == 0:
            return x1
        magnitude = abs(value)
        hi = x1 + 1
        while upper(hi) < magnitude:
            hi *= 2
        y = bisect(lambda y: upper(y) - magnitude, x1, hi)
        return 2 * x1 - y if value < 0 else y

    return position, value_at


def arcsinh(t, m, a):
    t, m, a = mpf(t), mpf(m), mpf(a)

    def position(value):
        return (mp.asinh(mpf(value) * mp.sinh(m * LN10) / t) + a * LN10) / ((m + a) * LN10)

    def value_at(position):
        return t * mp.sinh(mpf(position) * (m + a) * LN10 - a * LN10) / mp.sinh(m * LN10)

    return position, value_at


def log(offset, decades):
    offset, decades = mpf(offset), mpf(decades)

    def position(value):
        return (mp.log10(mpf(value)) - mp.log10(offset)) / decades

    def value_at(position):
        return offset * mpf(10) ** (mpf(position) * decades)

    return position, value_at


def flowutils_positions(kind, settings, values):
    data = np.array(values, dtype=np.float64)
    if kind == "logicle":
        return flowutils.transforms.logicle(data, None, **settings)
    if kind == "hyperlog":
        return flowutils.transforms.hyperlog(data, None, **settings)
    if kind == "arcsinh":
        return flowutils.transforms.asinh(data, None, **settings)
    top = settings["offset"] * 10 ** settings["decades"]
    return flowutils.transforms.log(data, None, t=top, m=settings["decades"])


# T, W, M, A. The first is the Logicle default, the next two the examples of
# the Gating-ML 2.0 specification, then settings like the ones in the
# workspaces of a ZE5 (top 214748) and an A8 (top 1e7, five decades).
TWMA = [
    (262144, 0.5, 4.5, 0),
    (1000, 1, 4, 0),
    (1000, 1, 4, 1),
    (10000, 1.2, 4.2, 0.5),
    (214748, 0.5, 4.3319291278, 0),
    (1e7, 1, 5, 0),
    (4194304, 0.25, 5.42, -0.25),
]
CASES = (
    [("logicle", dict(t=t, w=w, m=m, a=a)) for t, w, m, a in TWMA + [(262144, 0, 4.5, 0)]]
    + [("hyperlog", dict(t=t, w=w, m=m, a=a)) for t, w, m, a in TWMA + [(1000, 0.01, 4, 1)]]
    + [("arcsinh", dict(t=t, m=m, a=a)) for t, m, a in [(1000, 4, 1), (1000, 5, 0), (1000, 3, 2), (262144, 4.5, 0), (214748, 4.33, 0.5)]]
    + [("log", dict(offset=o, decades=d)) for o, d in [(1, 5), (1, 5.4185399219516), (10, 4), (0.1, 5), (2.62144, 5)]]
)
FRACTIONS = [1e-7, 1e-6, 1e-5, 1e-4, 3e-4, 1e-3, 3e-3, 0.01, 0.03, 0.1, 0.3, 0.7, 1.0, 1.5, 10.0]
FIXED = [-10, -5, -1, 0.3, 1, 3, 10, 100, 1000]
POSITIONS = [-0.2, -0.05, 0, 0.01, 0.1, 0.2, 0.25, 0.26, 0.3, 0.5, 0.75, 0.9, 1, 1.1]


def main():
    out = sys.argv[1]
    cases = []
    worst = 0.0
    for kind, settings in CASES:
        if kind == "logicle":
            position, value_at = mirrored(*logicle_curve(**settings))
        elif kind == "hyperlog":
            position, value_at = mirrored(*hyperlog_curve(**settings))
        elif kind == "arcsinh":
            position, value_at = arcsinh(**settings)
        else:
            position, value_at = log(**settings)

        if kind == "log":
            top = settings["offset"] * 10 ** settings["decades"]
            values = [settings["offset"] * f for f in (0.03, 0.5, 1, 1.7, 30, 4000)] + [top * f for f in (0.01, 0.5, 1, 3)]
        else:
            top = settings["t"]
            values = [0.0] + [top * f for f in FRACTIONS] + [-top * f for f in FRACTIONS[:10]] + [float(v) for v in FIXED]
        values = sorted(set(float(v) for v in values))
        positions = [float(position(v)) for v in values]
        other = [float(v) for v in flowutils_positions(kind, settings, values)]
        for v, want, got in zip(values, positions, other):
            worst = max(worst, abs(want - got))
            if abs(want - got) > 1e-10:
                sys.exit(f"{kind} {settings} at {v}: mpmath {want!r}, FlowUtils {got!r}")
        cases.append(
            {
                "kind": kind,
                "settings": settings,
                "values": values,
                "positions": positions,
                "flowutils": other,
                "at": POSITIONS,
                "value_at": [float(value_at(p)) for p in POSITIONS],
            }
        )
    document = {
        "about": "Positions of data values on log, arcsinh, Logicle and Hyperlog axes. "
        "'positions' and 'value_at' are the Gating-ML 2.0 definitions evaluated with 40 digits (mpmath); "
        "'flowutils' is the FlowUtils C code. Made by tools/reference/transforms/make_transform_vectors.py.",
        "flowutils_version": flowutils.__version__,
        "cases": cases,
    }
    with open(out, "w", encoding="utf-8") as handle:
        json.dump(document, handle, indent=1)
        handle.write("\n")
    print(f"{len(cases)} cases, {sum(len(c['values']) for c in cases)} values, worst mpmath to FlowUtils difference {worst:.2e}")


if __name__ == "__main__":
    main()
