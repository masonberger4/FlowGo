"""FlowGo's Python bridge for plugins.

FlowGo puts this file next to the run's input and adds its folder to
PYTHONPATH, so a plugin script can write::

    import flowgo_plugin as fg
    names, rows = fg.read_input()        # input parameter names, event rows
    k = int(fg.option("k", "10"))       # a setting from the plugin's dialog
    fg.progress(1, 3)                    # optional: shown in FlowGo's status
    fg.write_output({"Cluster": labels}) # one list per output, one value per row

Only the standard library is used. ``read_input_numpy`` gives a NumPy array
when NumPy is installed.
"""

import csv
import json
import os
import sys


def request():
    """The run's request: plugin, inputs, events, seed, options and paths."""
    with open(os.environ["FLOWGO_REQUEST"], encoding="utf-8") as f:
        return json.load(f)


def option(name, default=None):
    """A setting from the plugin's dialog, as text."""
    return request().get("options", {}).get(name, default)


def seed():
    """The run's seed. Use it for every random choice, so a run repeats."""
    return int(os.environ.get("FLOWGO_SEED", "1"))


def read_input():
    """The input: a list of parameter names and a list of rows of floats."""
    with open(os.environ["FLOWGO_INPUT"], newline="", encoding="utf-8") as f:
        reader = csv.reader(f)
        names = next(reader)
        rows = [[float(v) for v in row] for row in reader]
    return names, rows


def read_input_numpy():
    """The input as (names, array of shape events x parameters). Needs NumPy."""
    import numpy as np

    with open(os.environ["FLOWGO_INPUT"], encoding="utf-8") as f:
        names = f.readline().rstrip("\r\n").split(",")
    data = np.loadtxt(os.environ["FLOWGO_INPUT"], delimiter=",", skiprows=1, ndmin=2)
    return names, data


def progress(step, of):
    """Tells FlowGo how far the run is."""
    print(f"progress {int(step)} {int(of)}", flush=True)


def write_output(columns):
    """Writes the results: a dict of output name to one value per input row."""
    names = list(columns)
    data = [list(columns[n]) for n in names]
    rows = len(data[0]) if data else 0
    with open(os.environ["FLOWGO_OUTPUT"], "w", newline="", encoding="utf-8") as f:
        writer = csv.writer(f)
        writer.writerow(names)
        for i in range(rows):
            writer.writerow([repr(float(col[i])) for col in data])


if __name__ == "__main__":
    sys.exit("flowgo_plugin is a library for FlowGo plugins.")
