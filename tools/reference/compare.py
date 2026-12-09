#!/usr/bin/env python3
"""Compare the FlowGo FCS reader with FlowIO on any set of FCS files.

    python3 compare.py [--manifest manifest.csv] [PATH ...]

PATH is an FCS file or a folder, searched recursively for *.fcs. A manifest
is a CSV with a `path` column. For each file the Rust reader and FlowIO each
produce a digest (see fcs_digest.py); the digests must be identical. A digest
holds a SHA-256 over all keywords and one over every data column, so "match"
means every keyword and every value of every event agrees.

The output names files and parameters only. It never prints keyword values,
so it is safe to run on private lab data. Exit status is 0 when all match.
"""

import argparse
import csv
import pathlib
import subprocess
import sys

REPO = pathlib.Path(__file__).resolve().parents[2]
# Works under `python -I` too, which leaves the script folder off the path.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import fcs_digest  # noqa: E402


def collect(args):
    paths = []
    if args.manifest:
        with open(args.manifest, newline="") as fh:
            paths += [row["path"] for row in csv.DictReader(fh)]
    for p in map(pathlib.Path, args.paths):
        if p.is_dir():
            paths += sorted(str(f) for f in p.rglob("*") if f.suffix.lower() == ".fcs")
        else:
            paths.append(str(p))
    return paths


def rust_digests(paths):
    subprocess.run(
        ["cargo", "build", "--release", "--quiet", "--example", "fcs_digest"], cwd=REPO, check=True
    )
    exe = REPO / "target" / "release" / "examples" / "fcs_digest"
    out = {}
    for i in range(0, len(paths), 200):
        chunk = paths[i : i + 200]
        result = subprocess.run(
            [str(exe), "--mask", "standard", "--primary-text-only", *chunk],
            capture_output=True,
            text=True,
        )
        current = None
        for line in result.stdout.splitlines():
            if line.startswith("== "):
                current = line[3:]
                out[current] = []
            elif current is not None:
                out[current].append(line)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--manifest", help="CSV with a path column")
    parser.add_argument("paths", nargs="*", help="FCS files or folders")
    args = parser.parse_args()
    paths = collect(args)
    if not paths:
        parser.error("no FCS files given")

    ours = rust_digests(paths)
    same = 0
    different = []
    for path in paths:
        try:
            reference = fcs_digest.digest(path).splitlines()
        except Exception as e:  # noqa: BLE001 - a reference failure is reported, not fatal
            reference = [f"error {type(e).__name__}"]
        mine = ours.get(path, ["error no output"])
        if mine == reference:
            same += 1
            continue
        lines = [
            f"  line {n + 1}: ours `{a[:90]}` reference `{b[:90]}`"
            for n, (a, b) in enumerate(zip(mine, reference))
            if a != b
        ]
        if len(mine) != len(reference):
            lines.append(f"  ours has {len(mine)} lines, reference has {len(reference)}")
        different.append((path, lines[:5]))

    for path, lines in different:
        print(f"DIFFERENT {path}")
        print("\n".join(lines))
    print(f"{len(paths)} files compared, {same} identical, {len(different)} different")
    sys.exit(0 if not different else 1)


if __name__ == "__main__":
    main()
