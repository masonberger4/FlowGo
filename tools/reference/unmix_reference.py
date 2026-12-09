#!/usr/bin/env python3
"""Check FlowGo's compensation and unmixing against an independent solver.

    python3 unmix_reference.py --wsp WORKSPACE.wsp --fcs-dir FOLDER [--narrow]

For every sample of a FlowJo workspace that holds a matrix, the FCS file its
DataSet names is looked up in FOLDER by file name. FlowGo unmixes it through
its event cache (the `unmix_digest` example of crates/flowgo-comp). This
script reads the same matrix with regular expressions and the same events
with FlowIO, and solves the fit with numpy's least-squares routine: raw =
transpose(matrix) x abundance, per event. That shares no code with FlowGo:
another XML reader, another FCS reader, another solver.

Each result (one unmixed parameter of one sample) is reduced to its event
count, sum, sum of absolute values, smallest and largest value, and its
first, middle and last value. Two results agree when all of those are within
the tolerance: 1e-9 relative for 64-bit results, 1e-6 with --narrow, which
stores results as 32-bit floats the way FlowGo does by default.

The output names files and parameters only. It never prints keyword values,
so it is safe to run on private lab data. Exit status is 0 when all agree.
"""

import argparse
import html
import pathlib
import re
import subprocess
import sys
import urllib.parse
import warnings

import flowio
import numpy as np

REPO = pathlib.Path(__file__).resolve().parents[2]

SAMPLE = re.compile(r"<Sample>(.*?)</Sample>", re.S)
DATA_SET = re.compile(r'<DataSet\s[^>]*?uri="([^"]*)"')
MATRIX = re.compile(r"<transforms:spilloverMatrix\b([^>]*)>(.*?)</transforms:spilloverMatrix>", re.S)
PARAMETERS = re.compile(r"<data-type:parameters>(.*?)</data-type:parameters>", re.S)
PARAMETER = re.compile(r'<data-type:parameter\s[^>]*?data-type:name="([^"]*)"')
ROW = re.compile(r'<transforms:spillover\s[^>]*?data-type:parameter="([^"]*)"[^>]*>(.*?)</transforms:spillover>', re.S)
COEFFICIENT = re.compile(
    r'<transforms:coefficient\s[^>]*?data-type:parameter="([^"]*)"\s[^>]*?transforms:value="([^"]*)"'
)
ATTRIBUTE = re.compile(r'([\w:.-]+)="([^"]*)"')


def samples(text):
    """Yields (file name, matrix) for every sample that holds a matrix."""
    for sample in SAMPLE.finditer(text):
        body = sample.group(1)
        data_set = DATA_SET.search(body)
        found = MATRIX.search(body)
        if not data_set or not found:
            continue
        name = urllib.parse.unquote(html.unescape(data_set.group(1))).replace("\\", "/").rsplit("/", 1)[-1]
        attributes = {k: html.unescape(v) for k, v in ATTRIBUTE.findall(found.group(1))}
        listed = PARAMETERS.search(found.group(2))
        outputs = [html.unescape(p) for p in PARAMETER.findall(listed.group(1))] if listed else []
        rows = {}
        detectors = []
        for parameter, row in ROW.findall(found.group(2)):
            coefficients = {html.unescape(d): float(v) for d, v in COEFFICIENT.findall(row)}
            rows[html.unescape(parameter)] = coefficients
            detectors += [d for d in coefficients if d not in detectors]
        outputs = outputs or list(rows)
        matrix = np.array([[rows[o].get(d, 0.0) for d in detectors] for o in outputs])
        prefix, suffix = attributes.get("prefix", ""), attributes.get("suffix", "")
        yield name, {
            "names": [f"{prefix}{o}{suffix}" for o in outputs],
            "detectors": detectors,
            "matrix": matrix,
        }


def read_detectors(path, detectors):
    """The raw values of the named parameters, one column each, as float64."""
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        f = flowio.FlowData(str(path), ignore_offset_error=True, ignore_offset_discrepancy=True)
    file_type = f.text["datatype"].strip().upper()
    if file_type == "F":
        events = np.frombuffer(f.events, dtype=np.float32)
    elif file_type == "D":
        events = np.frombuffer(f.events, dtype=np.float64)
    else:
        events = np.asarray(f.events)
    events = events.reshape(-1, f.channel_count)
    names = [f.text.get(f"p{n}n", "") for n in range(1, f.channel_count + 1)]
    columns = []
    for detector in detectors:
        n = names.index(detector) + 1
        kind = f.text.get(f"p{n}datatype", file_type).strip().upper()
        if kind != file_type:
            raise ValueError(f"parameter {detector} is stored as {kind} in a {file_type} file")
        columns.append(events[:, n - 1].astype(np.float64))
    return np.column_stack(columns)


def reference(path, entry, narrow):
    raw = read_detectors(path, entry["detectors"])
    # One least-squares problem per event, solved together: the unknowns are
    # the abundances, the equations are the detectors.
    fit, *_ = np.linalg.lstsq(entry["matrix"].T, raw.T, rcond=None)
    out = {}
    for name, values in zip(entry["names"], fit):
        if narrow:
            values = values.astype(np.float32).astype(np.float64)
        n = len(values)
        out[name] = [n, values.sum(), np.abs(values).sum(), values.min(), values.max(), values[0], values[n // 2], values[-1]]
    return out


def flowgo(wsp, fcs_dir, narrow):
    subprocess.run(
        ["cargo", "build", "--release", "--quiet", "-p", "flowgo-comp", "--example", "unmix_digest"],
        cwd=REPO,
        check=True,
    )
    exe = REPO / "target" / "release" / "examples" / "unmix_digest"
    command = [str(exe), "--wsp", str(wsp), "--fcs-dir", str(fcs_dir)] + (["--narrow"] if narrow else [])
    result = subprocess.run(command, capture_output=True, text=True)
    sys.stderr.write(result.stderr)
    out = {}
    for line in result.stdout.splitlines():
        fields = line.split("\t")
        if fields[1] == "error":
            out.setdefault(fields[0], {})["error"] = fields[2]
        else:
            out.setdefault(fields[0], {})[fields[1]] = [int(fields[2])] + [float(v) for v in fields[3:]]
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--wsp", required=True, help="FlowJo workspace or matrix file")
    parser.add_argument("--fcs-dir", required=True, help="folder holding the workspace's FCS files")
    parser.add_argument("--narrow", action="store_true", help="compare results stored as 32-bit floats")
    args = parser.parse_args()
    tolerance = 1e-6 if args.narrow else 1e-9

    text = pathlib.Path(args.wsp).read_text(encoding="utf-8")
    ours = flowgo(args.wsp, args.fcs_dir, args.narrow)
    compared = agreed = 0
    worst = 0.0
    different = []
    files = 0
    for name, entry in samples(text):
        files += 1
        mine = ours.get(name, {})
        if "error" in mine:
            different.append(f"{name}: FlowGo reported {mine['error']}")
            continue
        try:
            wanted = reference(pathlib.Path(args.fcs_dir) / name, entry, args.narrow)
        except Exception as e:  # noqa: BLE001 - a reference failure is reported, not fatal
            different.append(f"{name}: the reference failed with {type(e).__name__}")
            continue
        for output, want in wanted.items():
            compared += 1
            got = mine.get(output)
            if got is None or got[0] != want[0]:
                different.append(f"{name} {output}: missing or another event count")
                continue
            # Differences are measured against the size of the values, so a
            # sum that cancels to nearly zero is not held to its own size.
            scale = max(want[2] / max(want[0], 1), 1e-300)
            sums = max(abs(got[1] - want[1]), abs(got[2] - want[2])) / max(want[2], 1e-300)
            points = max(abs(g - w) / max(abs(w), scale) for g, w in zip(got[3:], want[3:]))
            error = max(sums, points)
            worst = max(worst, error)
            if error <= tolerance:
                agreed += 1
            else:
                different.append(f"{name} {output}: relative difference {error:.3g}")

    for line in different[:40]:
        print(f"DIFFERENT {line}")
    if len(different) > 40:
        print(f"... and {len(different) - 40} more")
    print(
        f"{files} samples, {compared} results compared, {agreed} agree within {tolerance:g}, "
        f"{len(different)} differ, largest relative difference {worst:.3g}"
    )
    sys.exit(0 if not different and compared else 1)


if __name__ == "__main__":
    main()
