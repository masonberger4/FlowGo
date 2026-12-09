# Reference comparison tools

These scripts check the FlowGo FCS reader against open-source readers, and
FlowGo's compensation and unmixing against an independent solver. They are
test tools only and nothing here ships with FlowGo.

| Reader | Role |
|---|---|
| [FlowIO](https://github.com/whitews/FlowIO) 1.4.0 | Main reference. It is the reader inside FlowKit. |
| [fcsparser](https://github.com/eyurtsev/fcsparser) 0.2.8 | Second reference, for files FlowIO refuses (24-bit integers, several data sets in one file). |

## Setup

```sh
python3 -m venv .venv
.venv/bin/pip install -r tools/reference/requirements.txt
```

## Compare any files

```sh
.venv/bin/python tools/reference/compare.py --manifest /path/to/manifest.csv
.venv/bin/python tools/reference/compare.py /path/to/folder /path/to/file.fcs
```

Each file is read by both readers and reduced to a digest: the FCS version,
the delimiter, a SHA-256 over all keywords and values, the event and parameter
counts, and a SHA-256 of every data column as 64-bit floats. Two digests match
only if every keyword and every value of every event is the same.

The output lists file and parameter names and never keyword values, so it can
be run on private lab data. Do not commit digests of private files.

## Compare compensation and unmixing

```sh
.venv/bin/python tools/reference/unmix_reference.py --wsp /path/to/workspace.wsp --fcs-dir /path/to/fcs
```

For every sample of a FlowJo workspace that holds a matrix, the FCS file its
`DataSet` names is looked up in the folder by file name. FlowGo unmixes it
through the event cache (the `unmix_digest` example of `crates/flowgo-comp`).
The script reads the same matrix with regular expressions and the same events
with FlowIO, and solves the fit with `numpy.linalg.lstsq`, so the two sides
share no code. Each unmixed parameter is reduced to its event count, sum, sum
of absolute values, smallest and largest value and three single events, and
all of those must agree within one part in a billion. `--narrow` compares
results stored as 32-bit floats, FlowGo's default, within one part in a
million.

This checks FlowGo's arithmetic and its path from file to cache. It does not
check that FlowJo computes the same thing from the same matrix. That needs a
workspace FlowJo itself wrote, with a matrix and statistics on unmixed
parameters.

## Regenerate the golden digests

The golden files in `crates/flowgo-fcs/tests/data/golden/` were made with:

```sh
cd crates/flowgo-fcs/tests/data
for f in facscalibur_fcs2.0_int16 fortessa_fcs3.0_float_be macsquant_fcs3.1_supplemental_text cyflow_cube8_fcs3.0_int16; do
  python ../../../../tools/reference/fcs_digest.py public/$f.fcs | tail -n +2 > golden/$f.flowio.digest
done
python ../../../../tools/reference/fcs_digest.py --reader fcsparser public/cytek_xp5_fcs3.0_int24.fcs \
  | tail -n +2 > golden/cytek_xp5_fcs3.0_int24.fcsparser.digest
```

## Where the reference readers differ from FlowGo's defaults

The comparison runs the Rust reader with two options that make it behave like
the reference readers. FlowGo's own defaults differ, on purpose:

* **Integer masking.** FlowIO and fcsparser clear the bits of a stored integer
  above the next power of two at or over `$PnR`, as the standard words it.
  Bio-Rad ZE5 files declare `$PnR = 2147483647` and store timer words above
  2^31, so that rule wraps every one of them. FlowGo masks only when `$PnR`
  is an exact power of two.
* **Supplemental TEXT.** FlowIO ignores it. FlowGo reads it, and skips it with
  a warning when it is not really TEXT (one instrument stores a ZIP archive
  there).
* **`$PnDATATYPE` (FCS 3.2).** FlowIO does not know it and reads every value
  with the file-wide type. `fcs_digest.py` reinterprets those columns so the
  comparison is still exact.
