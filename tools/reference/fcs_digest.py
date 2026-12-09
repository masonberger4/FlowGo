#!/usr/bin/env python3
"""Print a digest of FCS files as read by FlowIO, an open reference reader.

The output format matches `cargo run --example fcs_digest`, so the two can be
compared with `diff`. See README.md in this folder.

FlowIO applies the integer bit mask exactly as the FCS standard words it, so
run the Rust side with `--mask standard` when comparing.

FlowIO does not know `$PnDATATYPE` (FCS 3.2). It reads every value of a mixed
file with the type in `$DATATYPE`. For a float file with 32-bit integer
parameters the bytes are the same either way, so this script reinterprets
those columns as unsigned integers.
"""

import hashlib
import sys
import warnings

import flowio
import numpy as np


def ascii_only(text, lower=False):
    out = "".join(c for c in text if " " <= c <= "~" and c != "$")
    return out.lower() if lower else out


def digest(path):
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        f = flowio.FlowData(path, ignore_offset_error=True, ignore_offset_discrepancy=True)
    with open(path, "rb") as fh:
        fh.seek(f.header["text_start"])
        delimiter = fh.read(1)[0]

    lines = [f"version FCS{f.header['version']}", f"delimiter {delimiter}"]
    pairs = {}
    for k, v in f.text.items():
        pairs[ascii_only(k, lower=True)] = ascii_only(v)
    h = hashlib.sha256()
    for k in sorted(pairs):
        h.update(k.encode())
        h.update(b"\x00")
        h.update(pairs[k].encode())
        h.update(b"\x01")
    par = f.channel_count
    lines += [f"keywords {len(pairs)}", f"text_sha256 {h.hexdigest()}", f"par {par}", f"tot {f.event_count}"]

    file_type = f.text["datatype"].strip().upper()
    events = np.asarray(f.events)
    if file_type == "F":
        events = np.frombuffer(f.events, dtype=np.float32)
    elif file_type == "D":
        events = np.frombuffer(f.events, dtype=np.float64)
    events = events.reshape(-1, par) if par else events.reshape(0, 0)
    for n in range(1, par + 1):
        kind = f.text.get(f"p{n}datatype", file_type).strip().upper()
        bits = int(f.text[f"p{n}b"])
        column = np.ascontiguousarray(events[:, n - 1])
        if kind == "I" and file_type == "F":
            column = column.view(np.uint32)
        elif kind != file_type:
            raise SystemExit(f"{path}: cannot reinterpret {file_type} data as {kind}")
        sha = hashlib.sha256(column.astype("<f8").tobytes()).hexdigest()
        name = ascii_only(f.text.get(f"p{n}n", f"P{n}"))
        lines.append(f"param {n} {kind} {bits} {sha} {name}")
    return "\n".join(lines)


def digest_fcsparser(path):
    """Digest from fcsparser, a second open reader. It handles a few files
    FlowIO refuses (24-bit integers, several data sets in one file). Keyword
    lines are left out because fcsparser normalizes TEXT differently."""
    import fcsparser

    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        meta, data = fcsparser.parse(path, reformat_meta=False)
    version = meta["__header__"]["FCS format"].decode()
    par = int(meta["$PAR"])
    values = data.to_numpy()
    lines = [f"version {version}", f"par {par}", f"tot {values.shape[0]}"]
    file_type = meta["$DATATYPE"].strip().upper()
    for n in range(1, par + 1):
        bits = int(meta[f"$P{n}B"])
        sha = hashlib.sha256(np.ascontiguousarray(values[:, n - 1]).astype("<f8").tobytes()).hexdigest()
        name = ascii_only(meta.get(f"$P{n}N", f"P{n}"))
        lines.append(f"param {n} {file_type} {bits} {sha} {name}")
    return "\n".join(lines)


def main():
    failed = False
    args = sys.argv[1:]
    reader = digest
    if args[:2] == ["--reader", "fcsparser"]:
        reader, args = digest_fcsparser, args[2:]
    elif args[:2] == ["--reader", "flowio"]:
        args = args[2:]
    for path in args:
        print(f"== {path}")
        try:
            print(reader(path))
        except Exception as e:  # noqa: BLE001 - report and carry on with the next file
            failed = True
            print(f"error {type(e).__name__}: {e}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
