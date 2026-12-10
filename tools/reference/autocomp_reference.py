#!/usr/bin/env python3
"""Check FlowGo's automatic compensation against an independent implementation.

    python3 autocomp_reference.py --control NAME=FILE.fcs [--control ...]
        [--unstained NAME] [--internal] [--no-scatter-gate] [--no-match]
        [--compensation] [--no-flowgo] [--slopes]
    python3 autocomp_reference.py --synthetic FOLDER [--slopes]

Every --control is one single-stain or unstained control. Nothing says which
is which unless --unstained names one: the control's name and its events
decide, the way `flowgo_comp::auto` does it.

The script works out, with numpy and FlowIO only, which control is unstained,
which detector each stain peaks in, which events are stained and which are
the matching unstained ones, and the medians of both in every detector. It
then builds the spectral signatures (or, with --compensation, the spillover
matrix). Unless --no-flowgo is given it runs FlowGo on the same files (the
`auto_digest` example of crates/flowgo-comp) and compares every number:
roles, detectors, event counts, thresholds within 1e-9, medians and matrix
within 1e-9. That shares the method but no code: another FCS reader, another
language, numpy's quantiles and medians.

--slopes adds a check of the method itself against other solvers. For each
stain it fits detector against peak detector over the control's events with
scipy's Theil-Sen estimator and scikit-learn's Huber regression, and reports
how far the signature from the medians is from those slopes. (A repeated
median fit is not used: it follows the unstained majority of the events,
whose slope is the autofluorescence and not the stain.) It needs scipy and
scikit-learn, which the other checks do not.

--synthetic writes four made-up control files into FOLDER (cells that glow,
debris, three stains with known signatures and an unstained tube whose name
says nothing) and runs everything on them, so the error against the truth
can be reported as well.

The output names controls as given on the command line, detectors and
numbers only. It never prints keyword values, so it is safe to run on private
lab data. Exit status is 0 when FlowGo agrees.
"""

import argparse
import math
import pathlib
import re
import subprocess
import sys
import warnings

import flowio
import numpy as np

REPO = pathlib.Path(__file__).resolve().parents[2]
TOLERANCE = 1e-9

# The defaults of flowgo_comp::auto::AutoOptions.
DEFAULTS = {
    "scatter_gate": True,
    "scatter_coverage": 0.99,
    "match_scatter": True,
    "internal": False,
    "unstained_quantile": 0.995,
    "brightest": 0.5,
    "min_events": 20,
    "min_positive_fraction": 0.02,
    "min_separation": 2.0,
    "unstained_tolerance": 1.0,
}
TAIL = 0.99
BULK = 0.95
MATCH_BAND = (0.1, 0.9)
ROUNDS = 4

SCATTER_SKIP = ("time", "width", "saturated", "sorted", "row", "column", "phase", "trigger", "info", "event")


# --- Reading -------------------------------------------------------------


def read_fcs(path):
    """Names, labels, ranges and the events of an FCS file as float64."""
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        f = flowio.FlowData(str(path), ignore_offset_error=True, ignore_offset_discrepancy=True)
    count = f.channel_count
    file_type = f.text["datatype"].strip().upper()
    names = [f.text.get(f"p{n}n", "") for n in range(1, count + 1)]
    labels = [f.text.get(f"p{n}s", "").strip() for n in range(1, count + 1)]
    ranges = [float(f.text.get(f"p{n}r", "0") or 0) for n in range(1, count + 1)]
    if file_type == "F":
        raw = np.frombuffer(f.events, dtype=np.float32).reshape(-1, count)
        data = raw.astype(np.float64)
        for n in range(1, count + 1):
            kind = f.text.get(f"p{n}datatype", file_type).strip().upper()
            if kind == "I":
                # An integer stored among 32-bit floats: read its bits again.
                data[:, n - 1] = np.ascontiguousarray(raw[:, n - 1]).view(np.uint32).astype(np.float64)
    elif file_type == "D":
        data = np.frombuffer(f.events, dtype=np.float64).reshape(-1, count).copy()
    else:
        data = np.asarray(f.events, dtype=np.float64).reshape(-1, count)
    return names, labels, ranges, data


def is_scatter(name, label):
    for text in (name, label):
        low = text.strip().lower()
        if low.startswith(("fsc", "ssc")) or re.match(r"^(fs|ss)\d", low) or "scatter" in low or "lightloss" in low:
            return True
    return False


def is_area(name):
    return name.strip().upper().endswith("-A")


def channels(names, labels):
    """The fluorescence detectors, the two scatter parameters and the
    saturation flag of a file, by parameter position."""
    any_area = any(is_area(n) for n in names)
    detectors, forward, side, flag = [], None, None, None
    for at, (name, label) in enumerate(zip(names, labels)):
        low = name.strip().lower()
        if low == "saturated":
            flag = at
            continue
        if is_scatter(name, label):
            if any_area and not is_area(name):
                continue
            both = (name + " " + label).lower()
            first = both.lstrip()
            if first.startswith(("fsc", "fs")) or "forward" in both:
                forward = at if forward is None else forward
            elif (first.startswith(("ssc", "ss")) or "side" in both) and "imaging" not in both:
                side = at if side is None else side
            continue
        if any(low.startswith(skip) for skip in SCATTER_SKIP) or low.startswith("img") or re.match(r"^t\d+$", low):
            continue
        if any_area and not is_area(name):
            continue
        detectors.append(at)
    scatter = (forward, side) if forward is not None and side is not None else None
    return detectors, scatter, flag


class Control:
    def __init__(self, name, path):
        self.name = name
        names, labels, ranges, data = read_fcs(path)
        detectors, scatter, flag = channels(names, labels)
        self.detector_names = [names[i] for i in detectors]
        self.detector_labels = [labels[i] for i in detectors]
        self.values = data[:, detectors]
        self.scatter = (data[:, scatter[0]], data[:, scatter[1]]) if scatter else None
        usable = np.ones(len(data), dtype=bool)
        for at in detectors:
            if ranges[at] > 1:
                usable &= ~(data[:, at] >= ranges[at] - 1)
        if flag is not None:
            usable &= data[:, flag] == 0
        self.usable = usable


# --- The method ----------------------------------------------------------


def quantile(values, p):
    return float(np.quantile(values, p))


def median(values):
    return float(np.median(values))


def rsd(values):
    mid = np.median(values)
    return 1.4826 * float(np.median(np.abs(values - mid)))


def scatter_gate(x, y, usable, coverage):
    """The main population on the two scatter parameters: an ellipse fitted
    again and again to the events inside it, on a squashed scale."""
    keep = usable & np.isfinite(x) & np.isfinite(y)
    if keep.sum() < 10:
        return keep

    def squash(v):
        scale = max(abs(median(v[keep])), rsd(v[keep])) / 10.0
        return np.arcsinh(v / scale) if scale > 0 and math.isfinite(scale) else None

    tx, ty = squash(x), squash(y)
    if tx is None or ty is None:
        return keep
    cut = -2.0 * math.log(1.0 - coverage)
    factor = 1.0 - (cut / 2.0) * (1.0 - coverage) / coverage
    cx, cy = median(tx[keep]), median(ty[keep])
    sx, sy = rsd(tx[keep]), rsd(ty[keep])
    if sx <= 0 or sy <= 0:
        return keep
    a, b, c = sx * sx, 0.0, sy * sy
    inside = None
    for _ in range(20):
        det = a * c - b * b
        if not det > 0:
            break
        dx, dy = tx - cx, ty - cy
        distance = (c * dx * dx - 2.0 * b * dx * dy + a * dy * dy) / det
        now = keep & (distance <= cut)
        if now.sum() < 10 or (inside is not None and np.array_equal(now, inside)):
            break
        inside = now
        px, py = tx[inside], ty[inside]
        cx, cy = float(px.mean()), float(py.mean())
        a = float(((px - cx) ** 2).mean()) / factor
        b = float(((px - cx) * (py - cy)).mean()) / factor
        c = float(((py - cy) ** 2).mean()) / factor
    return keep if inside is None else inside


def threshold_between_groups(values):
    """flowgo_comp::controls::threshold_between_groups, written again."""
    ordered = np.sort(values[np.isfinite(values)])
    if len(ordered) < 2:
        return None
    at = lambda fraction: float(ordered[int(math.floor((len(ordered) - 1) * fraction + 0.5))])
    floor = (at(1.0) - at(0.0)) * 1e-6
    cofactor = max(abs(at(0.25) - at(0.05)), abs(at(0.05)), floor)
    if cofactor <= 0:
        return None
    low, high = math.asinh(at(0.001) / cofactor), math.asinh(at(0.999) / cofactor)
    if not (math.isfinite(low) and math.isfinite(high)) or high <= low:
        return None
    bins = 256
    scaled = np.arcsinh(ordered / cofactor)
    index = np.clip(np.floor((scaled - low) / (high - low) * bins), 0, bins - 1).astype(int)
    histogram = np.bincount(index, minlength=bins).astype(float)
    total = float(len(ordered))
    sum_all = float((np.arange(bins) * histogram).sum())
    count_low = sum_low = 0.0
    best = None
    for b in range(bins - 1):
        count_low += histogram[b]
        sum_low += b * histogram[b]
        count_high = total - count_low
        if count_low == 0 or count_high == 0:
            continue
        gap = sum_low / count_low - (sum_all - sum_low) / count_high
        between = count_low * count_high * gap * gap
        if best is None or between > best[0]:
            best = (between, b)
    if best is None:
        return None
    edge = low + (best[1] + 1) / bins * (high - low)
    return math.sinh(edge) * cofactor


UNSTAINED_WORDS = ("unstain", "nostain", "blank", "autofluor")
UNSTAINED_PHRASES = ("no stain", "cells only", "beads only", "negative control")


def named_unstained(name):
    low = name.lower()
    words = [w for w in re.split(r"[^a-z0-9]+", low) if w]
    spaced = " ".join(words)
    return (
        any(w.startswith(UNSTAINED_WORDS) or w in ("unst", "uns") for w in words)
        or any(p in spaced for p in UNSTAINED_PHRASES)
    )


def column_stats(control, gated):
    """Per detector: the 99th and 95th percentiles and the median of the
    gated events."""
    tails, bulks, mids = [], [], []
    for j in range(control.values.shape[1]):
        v = control.values[gated, j]
        v = v[~np.isnan(v)]
        tails.append(quantile(v, TAIL) if len(v) else float("nan"))
        bulks.append(quantile(v, BULK) if len(v) else float("nan"))
        mids.append(median(v) if len(v) else float("nan"))
    return np.array(tails), np.array(bulks), np.array(mids)


def group_separation(low, high):
    """How far apart two groups of values are, in units of their own spread,
    on a scale that is linear near the low group and logarithmic above."""
    scale = max(abs(median(low)), rsd(low), 1e-300)
    low, high = np.arcsinh(low / scale), np.arcsinh(high / scale)
    spread = rsd(low) + rsd(high)
    gap = median(high) - median(low)
    return gap / spread if spread > 0 else float("inf")


def medians(control, mask):
    out = []
    for j in range(control.values.shape[1]):
        v = control.values[mask, j]
        v = v[~np.isnan(v)]
        out.append(median(v) if len(v) else float("nan"))
    return np.array(out)


def analyze(controls, declared_unstained=None, **overrides):
    options = dict(DEFAULTS, **overrides)
    reports = []
    for control in controls:
        gated = control.usable.copy()
        if options["scatter_gate"] and control.scatter is not None:
            gated = scatter_gate(control.scatter[0], control.scatter[1], control.usable, options["scatter_coverage"])
        report = {"name": control.name, "gated": gated, "role": "stain", "problem": None, "warnings": []}
        if gated.sum() < options["min_events"]:
            report["problem"] = "too few events"
        else:
            report["tail"], report["bulk"], report["mid"] = column_stats(control, gated)
            if np.isnan(report["tail"]).any():
                report["problem"] = "a detector holds no values"
        if report["problem"]:
            report["role"] = "failed"
        reports.append(report)

    live = [i for i, r in enumerate(reports) if r["problem"] is None]
    named = [i for i in live if named_unstained(controls[i].name)]
    unstained = None
    if declared_unstained is not None:
        unstained = [i for i in live if controls[i].name == declared_unstained][0]
    elif named:
        unstained = named[0]
    elif len(live) >= 2:
        bulks = np.array([reports[i]["bulk"] for i in live])
        lowest = bulks.min(axis=0)
        scores = ((bulks - lowest) / np.maximum(np.abs(lowest), 1e-300)).max(axis=1)
        order = np.argsort(scores, kind="stable")
        best, second = scores[order[0]], scores[order[1]]
        if best <= options["unstained_tolerance"] and second >= 2.0 * max(best, 0.1):
            unstained = live[int(order[0])]
    for i in named + ([unstained] if unstained is not None else []):
        reports[i]["role"] = "unstained"
        reports[i]["medians"] = medians(controls[i], reports[i]["gated"])

    universal = unstained is not None and not options["internal"]
    for i in live:
        report, control = reports[i], controls[i]
        if report["role"] != "stain":
            continue
        gated = report["gated"]
        if universal:
            source, pool = controls[unstained], reports[unstained]["gated"]
            start = int(np.argmax(report["tail"] - reports[unstained]["tail"]))
        else:
            source, pool = control, None
            start = int(np.argmax(report["tail"] - report["mid"]))
        primary = start
        settled = False
        for _ in range(ROUNDS):
            v = control.values[:, primary]
            if universal:
                reference = source.values[pool, primary]
                reference = reference[~np.isnan(reference)]
                threshold = quantile(reference, options["unstained_quantile"])
                negatives = pool
            else:
                inside = v[gated]
                threshold = threshold_between_groups(inside[~np.isnan(inside)])
                if threshold is None:
                    report["problem"] = "the events do not differ in the peak detector"
                    break
                negatives = gated & (v <= threshold)
            positives = gated & (v > threshold)
            found = int(positives.sum())
            if universal:
                needed = max(options["min_events"], options["min_positive_fraction"] * gated.sum())
                if found < needed:
                    report["problem"] = "not brighter than the unstained control"
                    break
            else:
                if found < options["min_events"] or negatives.sum() < options["min_events"]:
                    report["problem"] = "no separate stained and unstained events"
                    break
                if group_separation(v[negatives], v[positives]) < options["min_separation"]:
                    report["problem"] = "one group of events only, and no unstained control"
                    break
            bright = positives
            if options["brightest"] < 1.0 and found >= 2 * options["min_events"]:
                bright = positives & (v >= quantile(v[positives], 1.0 - options["brightest"]))
            matched = False
            if options["match_scatter"] and control.scatter is not None and source.scatter is not None:
                x, y = control.scatter
                sx, sy = source.scatter
                bx, by = x[bright & ~np.isnan(x)], y[bright & ~np.isnan(y)]
                xlo, xhi = quantile(bx, MATCH_BAND[0]), quantile(bx, MATCH_BAND[1])
                ylo, yhi = quantile(by, MATCH_BAND[0]), quantile(by, MATCH_BAND[1])
                near = negatives & (sx >= xlo) & (sx <= xhi) & (sy >= ylo) & (sy <= yhi)
                if near.sum() >= 2 * options["min_events"]:
                    negatives, matched = near, True
            positive, negative = medians(control, bright), medians(source, negatives)
            if np.isnan(positive).any() or np.isnan(negative).any():
                report["problem"] = "a detector holds no values"
                break
            signal = positive - negative
            report.update(
                primary=primary,
                threshold=threshold,
                positive_mask=bright,
                negative_mask=negatives,
                positive=positive,
                negative=negative,
                matched=matched,
            )
            peak = int(np.argmax(signal))
            if peak == primary:
                settled = True
                break
            primary = peak
        if report["problem"] is None:
            if not settled:
                report["warnings"].append("the peak detector did not settle")
            signal = report["positive"] - report["negative"]
            base = source.values[report["negative_mask"], report["primary"]]
            spread = rsd(base[~np.isnan(base)])
            own = signal[report["primary"]]
            report["separation"] = own / (2.0 * spread) if spread > 0 else float("inf")
            if not own > 0:
                report["problem"] = "no signal in the peak detector"
        if report["problem"] is not None:
            report["role"] = "failed"
    return reports, unstained


def stains(reports):
    return [r for r in reports if r["role"] == "stain"]


def spectral_matrix(reports):
    rows = []
    for r in stains(reports):
        signal = r["positive"] - r["negative"]
        rows.append(np.maximum(signal / signal.max(), 0.0))
    return np.array(rows)


def compensation_matrix(reports):
    used = stains(reports)
    primaries = [r["primary"] for r in used]
    if len(set(primaries)) != len(primaries):
        raise ValueError("two controls peak in the same detector")
    rows = []
    for r in used:
        signal = r["positive"] - r["negative"]
        row = np.maximum(signal[primaries] / signal[r["primary"]], 0.0)
        rows.append(row)
    matrix = np.array(rows).reshape(len(used), len(used))
    np.fill_diagonal(matrix, 1.0)
    return matrix, primaries


# --- FlowGo --------------------------------------------------------------


def flowgo(arguments):
    subprocess.run(
        ["cargo", "build", "--release", "--quiet", "-p", "flowgo-comp", "--example", "auto_digest"],
        cwd=REPO,
        check=True,
    )
    command = [str(REPO / "target" / "release" / "examples" / "auto_digest")] + arguments
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode != 0:
        sys.exit(f"auto_digest failed: {result.stderr.strip()}")
    return [line.split("\t") for line in result.stdout.splitlines() if line]


def close(got, want):
    if math.isnan(got) and math.isnan(want):
        return True
    return abs(got - want) <= TOLERANCE * max(1.0, abs(got), abs(want))


def compare(lines, controls, reports, matrix, detector_names):
    problems = []
    index = {c.name: i for i, c in enumerate(controls)}
    seen_matrix = []
    for fields in lines:
        kind = fields[0]
        if kind == "detectors":
            if fields[1:] != detector_names:
                problems.append("detector lists differ")
        elif kind == "control":
            name, role, primary, gated, threshold, positive, negative = fields[1:8]
            r = reports[index[name]]
            want_primary = str(r["primary"]) if r["role"] == "stain" else "-"
            if role != r["role"] or primary != want_primary:
                problems.append(f"{name}: FlowGo says {role} {primary}, the reference {r['role']} {want_primary}")
                continue
            if int(gated) != int(r["gated"].sum()):
                problems.append(f"{name}: {gated} gated events against {int(r['gated'].sum())}")
            if r["role"] == "stain":
                if not close(float(threshold), r["threshold"]):
                    problems.append(f"{name}: threshold {threshold} against {r['threshold']}")
                counts = (int(r["positive_mask"].sum()), int(r["negative_mask"].sum()))
                if (int(positive), int(negative)) != counts:
                    problems.append(f"{name}: {positive} and {negative} events against {counts}")
        elif kind in ("positive", "negative", "medians"):
            r = reports[index[fields[1]]]
            want = r[kind]
            got = [float(x) for x in fields[2:]]
            if len(got) != len(want) or not all(close(g, w) for g, w in zip(got, want)):
                problems.append(f"{fields[1]}: {kind} medians differ")
        elif kind == "matrix":
            seen_matrix.append([float(x) for x in fields[2:]])
    got = np.array(seen_matrix)
    if got.size == 0 and matrix.size == 0:
        pass
    elif got.shape != matrix.shape:
        problems.append(f"matrix shape {got.shape} against {matrix.shape}")
    elif got.size and not all(close(g, w) for g, w in zip(got.ravel(), matrix.ravel())):
        problems.append(f"matrix differs by up to {np.abs(got - matrix).max():.3g}")
    return problems


# --- Other solvers -------------------------------------------------------


def slopes(control, report):
    """The signature as slopes of detector against peak detector, by two
    robust regressions that share nothing with the medians."""
    from scipy import stats
    from sklearn.linear_model import HuberRegressor

    primary = report["primary"]
    events = np.flatnonzero(report["gated"] & ~np.isnan(control.values).any(axis=1))
    events = events[:: max(1, len(events) // 2000)]
    x = control.values[events, primary]
    medians_signal = report["positive"] - report["negative"]
    ours = medians_signal / medians_signal[primary]
    rows = {"theil-sen": [], "huber": []}
    scale = max(float(np.abs(x).max()), 1.0)
    for j in range(control.values.shape[1]):
        y = control.values[events, j]
        if j == primary:
            for row in rows.values():
                row.append(1.0)
            continue
        rows["theil-sen"].append(float(stats.theilslopes(y, x)[0]))
        huber = HuberRegressor(max_iter=1000).fit((x / scale).reshape(-1, 1), y / scale)
        rows["huber"].append(float(huber.coef_[0]))
    return ours, {k: np.array(v) for k, v in rows.items()}


def cosine(a, b):
    return float(np.dot(a, b) / math.sqrt(np.dot(a, a) * np.dot(b, b)))


# --- Made-up controls with a known answer --------------------------------

SYNTHETIC_GLOW = [1.0, 0.9, 0.7, 0.5, 0.6, 0.4, 0.3, 0.2]
SYNTHETIC_DYES = {
    "dye one": [1.0, 0.55, 0.2, 0.05, 0.0, 0.0, 0.0, 0.0],
    "dye two": [0.0, 0.02, 0.1, 0.4, 1.0, 0.6, 0.15, 0.03],
    "dye three": [0.0, 0.0, 0.0, 0.01, 0.04, 0.2, 0.8, 1.0],
}


def write_fcs(path, names, data):
    """A little-endian FCS 3.1 file of 32-bit floats."""
    events, count = data.shape
    payload = data.astype("<f4").tobytes()

    def text(start):
        out = (
            f"|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08d}|"
            f"$ENDDATA|{start + len(payload) - 1:08d}|$BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|"
            f"$PAR|{count}|$TOT|{events}|"
        )
        for n, name in enumerate(names, 1):
            out += f"$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|4194304|"
        return out

    start = 58 + len(text(0))
    body = text(start)
    head = f"FCS3.1    {58:>8}{58 + len(body) - 1:>8}{start:>8}{start + len(payload) - 1:>8}{0:>8}{0:>8}"
    pathlib.Path(path).write_bytes(head.encode() + body.encode() + payload)


def synthetic(folder, events=20000, seed=1):
    """Writes an unstained control and three single-stain controls of cells
    that glow, with debris, and returns the --control entries for them."""
    folder = pathlib.Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    rng = np.random.default_rng(seed)
    names = ["FSC-A", "SSC-A"] + [f"D{n}-A" for n in range(1, 9)] + ["Saturated", "Time"]
    glow = np.array(SYNTHETIC_GLOW)
    entries = []
    for name, dye in [("tube 1", None)] + list(SYNTHETIC_DYES.items()):
        debris = rng.random(events) < 0.1
        size = np.where(debris, rng.normal(4000, 1200, events), rng.normal(50000, 6000, events))
        grain = np.where(debris, rng.normal(2500, 800, events), rng.normal(30000, 4500, events))
        own = np.where(debris, 0.15, 1.0) * np.exp(rng.normal(math.log(300), 0.35, events))
        amount = np.zeros(events)
        if dye is not None:
            stained = ~debris & (rng.random(events) < 0.4)
            amount = np.where(stained, 30000 * np.exp(rng.normal(0, 0.4, events)), 0.0)
        clean = own[:, None] * glow[None, :] + amount[:, None] * np.array(dye or [0] * 8)[None, :]
        values = clean + (10 + 0.02 * clean) * rng.normal(size=clean.shape)
        data = np.column_stack([size, grain, values, np.zeros(events), np.arange(events)])
        path = folder / f"{name}.fcs"
        write_fcs(path, names, data)
        entries.append(f"{name}={path}")
    return entries


# --- Command line --------------------------------------------------------


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--control", action="append", default=[], metavar="NAME=FILE")
    parser.add_argument(
        "--synthetic",
        metavar="FOLDER",
        help="write made-up controls with a known answer into FOLDER, use them and report the error",
    )
    parser.add_argument("--unstained", help="the name of the control that is unstained")
    parser.add_argument("--internal", action="store_true", help="take unstained events from each control itself")
    parser.add_argument("--no-scatter-gate", action="store_true")
    parser.add_argument("--no-match", action="store_true", help="do not match unstained events on scatter")
    parser.add_argument("--compensation", action="store_true", help="build a spillover matrix, not signatures")
    parser.add_argument("--no-flowgo", action="store_true", help="only run the reference")
    parser.add_argument("--slopes", action="store_true", help="compare with regression slopes")
    args = parser.parse_args()

    if args.synthetic:
        args.control = synthetic(args.synthetic)
    if not args.control:
        parser.error("give --control or --synthetic")
    controls = []
    for entry in args.control:
        name, _, path = entry.partition("=")
        controls.append(Control(name, path))
    detector_names = controls[0].detector_names
    if any(c.detector_names != detector_names for c in controls):
        sys.exit("the controls do not have the same detectors")

    overrides = {
        "internal": args.internal,
        "scatter_gate": not args.no_scatter_gate,
        "match_scatter": not args.no_match,
    }
    reports, _ = analyze(controls, args.unstained, **overrides)
    if args.compensation:
        matrix, primaries = compensation_matrix(reports)
    else:
        matrix = spectral_matrix(reports)

    for control, r in zip(controls, reports):
        line = f"{r['name']}: {r['role']}, {int(r['gated'].sum())} of {len(control.values)} events gated"
        if r["role"] == "stain":
            signal = r["positive"] - r["negative"]
            top = np.argsort(signal)[::-1][:4]
            shape = ", ".join(f"{detector_names[j]} {signal[j] / signal.max():.3f}" for j in top)
            line += (
                f", peak {detector_names[r['primary']]}, {int(r['positive_mask'].sum())} stained and "
                f"{int(r['negative_mask'].sum())} unstained events"
                f"{' matched on scatter' if r['matched'] else ''}, separation {r['separation']:.1f}; {shape}"
            )
        if r["problem"]:
            line += f" ({r['problem']})"
        for warning in r["warnings"]:
            line += f" [{warning}]"
        print(line)
    if args.compensation and len(matrix):
        print("spillover matrix over", [detector_names[p] for p in primaries])
        for row in matrix:
            print("  " + " ".join(f"{v:.6f}" for v in row))

    if args.synthetic:
        for r in stains(reports):
            signal = r["positive"] - r["negative"]
            error = np.abs(signal / signal.max() - np.array(SYNTHETIC_DYES[r["name"]])).max()
            print(f"{r['name']}: the signature is within {error:.4f} of the truth")
    if args.slopes:
        for control, r in zip(controls, reports):
            if r["role"] != "stain":
                continue
            ours, others = slopes(control, r)
            for solver, row in others.items():
                line = (
                    f"{r['name']}: {solver} slopes differ from the medians by up to "
                    f"{np.abs(row - ours).max():.4f} of the peak, cosine {cosine(np.maximum(row, 0), np.maximum(ours, 0)):.5f}"
                )
                if args.synthetic:
                    line += f", within {np.abs(row - np.array(SYNTHETIC_DYES[r['name']])).max():.4f} of the truth"
                print(line)

    if args.no_flowgo:
        return 0
    arguments = []
    for entry in args.control:
        arguments += ["--control", entry]
    if args.unstained:
        arguments += ["--unstained", args.unstained]
    for flag, on in (
        ("--internal", args.internal),
        ("--no-scatter-gate", args.no_scatter_gate),
        ("--no-match", args.no_match),
        ("--compensation", args.compensation),
    ):
        if on:
            arguments.append(flag)
    problems = compare(flowgo(arguments), controls, reports, matrix, detector_names)
    for problem in problems:
        print("DIFFERENT:", problem)
    print("FlowGo agrees with the reference" if not problems else f"{len(problems)} differences")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
