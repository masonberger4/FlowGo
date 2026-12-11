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

## Gating reference

`gating/` holds the reference for FlowJo's gating rule, which the engine in
`crates/flowgo-gate` is a port of.

| File | What it is |
|---|---|
| `gating/flowjo_gate.py` | The rule in plain Python, standard library only: FlowJo's biexponential table, the two bin functions, the polygon test with FlowJo's on-edge rule, the single-precision rescale, the single-precision geometric mean, and the digits FlowJo stores for a statistic (`flowjo_stored`, `flowjo_stored_text`). |
| `gating/make_test_vectors.py` | Writes `crates/flowgo-gate/tests/data/test_vectors.json` from the reference. The vectors are synthetic, so they are committed. Run it again after any change to the rule. |
| `gating/wsp_cases.py` | Copies the gates, axis scales and stored results out of a FlowJo workspace into a case file for the private check `crates/flowgo-gate/tests/private_workspaces.rs`. Needs `lxml`. |

```sh
python3 -I tools/reference/gating/make_test_vectors.py
python3 -I tools/reference/gating/wsp_cases.py /tmp/cases.json \
  --wsp "/path/to/Plate 1.wsp" --manifest /path/to/manifest.csv \
  --wsp /path/to/other.wsp --fcs-dir /path/to/its/fcs/files
FLOWGO_GATE_CASES=/tmp/cases.json \
  cargo test --release -p flowgo-gate --test private_workspaces -- --nocapture
```

A case file holds gate coordinates, counts and sample names from private
data. `wsp_cases.py` refuses to write it inside the repository. The test
prints totals, and a line for each number that differs from FlowJo's.

## Axis transform reference

`transforms/make_transform_vectors.py` writes
`crates/flowgo-gate/tests/data/transform_vectors.json`, the reference values
for the logarithmic, arcsinh, Logicle and Hyperlog scales. It uses two
references that share no code with FlowGo or with each other:

| Reference | Role |
|---|---|
| [mpmath](https://mpmath.org) | Evaluates the Gating-ML 2.0 definitions with 40 digits and finds each position by bisection. The Rust tests compare to these values. |
| [FlowUtils](https://github.com/whitews/FlowUtils) 1.2.2 | The C code inside FlowKit, taken from Moore and Parks' published Logicle and Hyperlog code. The script stops if it and mpmath differ by more than 1e-10. |

```sh
.venv/bin/python tools/reference/transforms/make_transform_vectors.py \
  crates/flowgo-gate/tests/data/transform_vectors.json
```

`transforms/wsp_transforms.py` copies every transform element of FlowJo
workspaces into a private case file for `tests/private_transforms.rs`, which
checks that each is read, written back as the same text, and usable as a gate
axis. It needs only the standard library.

These check FlowGo's arithmetic and its reading of FlowJo's elements. They do
not check what FlowJo computes on a log, arcsinh, Logicle or Hyperlog axis.
That needs a workspace FlowJo itself wrote with gates on such axes.

## Checking automatic compensation

```sh
.venv/bin/python tools/reference/autocomp_reference.py --synthetic /tmp/controls --slopes
.venv/bin/python tools/reference/autocomp_reference.py --control "Unstained=/path/a.fcs" --control "PE=/path/b.fcs"
```

`flowgo_comp::auto` finds, in single-stain and unstained controls nobody
gated, the unstained control, each stain's detector and the stained and
unstained events, and builds the matrix from their medians. The script does
the same with FlowIO and numpy and compares every number with FlowGo's (the
`auto_digest` example of `crates/flowgo-comp`): roles, detectors, event
counts, thresholds, medians and the matrix, within 1e-9. The method is
shared, the code is not.

`--synthetic` writes four made-up control files with known signatures first,
so the error against the truth is reported too. `--slopes` adds two solvers
that share nothing with the medians, a Theil-Sen fit (scipy) and a Huber
regression (scikit-learn) of every detector against the stain's detector; it
needs `pip install scipy scikit-learn`. The output names controls as given on
the command line and detectors only.

## Gating-ML 2.0 against FlowKit

`gatingml/flowkit_check.py` reads a Gating-ML document FlowGo wrote with
[FlowKit](https://github.com/whitews/FlowKit) 1.3.2, an independent Gating-ML
2.0 implementation, gates made-up events with it, and checks each gate's
events against the gate's definition in data units: compensation through the
document's `spectrumMatrix`, positions through its `flin`, `flog` and
`logicle` transformations, and the NOT and AND gates.

```sh
FLOWGO_GATINGML_OUT=/tmp/flowgo.xml cargo test -p flowgo-wsp --test gatingml
.venv/bin/pip install flowkit==1.3.2
.venv/bin/python tools/reference/gatingml/flowkit_check.py /tmp/flowgo.xml
```

On 2026-12-10 every checked gate matched event for event (200,000 events).
FlowKit's own export of the same document reads back in FlowGo with nothing
left out.
