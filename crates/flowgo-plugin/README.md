# Writing a FlowGo plugin

A plugin adds new parameters to a sample: cluster numbers, scores, a
classifier's labels. FlowGo runs it in its own process, so a plugin that
crashes or hangs never takes FlowGo with it.

## Install

Put each plugin in its own folder inside FlowGo's plugins folder. The
"Plugins…" window shows where that is, and its "Look again" button finds
plugins added while FlowGo is open. The folder's name is the plugin's id.

```
plugins/
  kmeans/
    plugin.json
    kmeans.py
```

## plugin.json

```json
{
  "name": "K-means",
  "version": "1.0",
  "description": "Clusters events with k-means.",
  "runtime": "python",
  "entry": "kmeans.py",
  "values": "linear",
  "outputs": [{ "name": "KMeans_cluster", "kind": "cluster" }],
  "options": [
    { "name": "k", "label": "Clusters", "default": "8" },
    { "name": "init", "default": "k-means++", "choices": ["k-means++", "random"] }
  ],
  "min_inputs": 2,
  "max_inputs": 200,
  "default_events": null,
  "timeout_seconds": 600
}
```

* `runtime`: `python` (Python 3), `r` (Rscript) or `command` (the entry is a
  program). FlowGo finds Python and R on the path, or in `FLOWGO_PYTHON` and
  `FLOWGO_RSCRIPT`.
* `values`: `linear` gives compensated values on the file's scale, as FlowJo
  gives its plugins; `scaled` gives each value's position on its plot axis,
  from 0 to 1.
* `outputs`: the parameters made. `cluster` gives the axis a whole-number
  range. A second run gets names with `_2`, `_3` and so on.
* `options`: settings shown in the window, passed as text.
* `default_events`: downsample to this many events unless the person picks
  another number; `null` runs on every event of the population.

## The script

```python
import flowgo_plugin as fg

names, rows = fg.read_input()          # or fg.read_input_numpy()
k = int(fg.option("k"))
fg.progress(0, 1)                      # optional
labels = my_kmeans(rows, k, seed=fg.seed())
fg.write_output({"KMeans_cluster": [label + 1 for label in labels]})
```

```r
source(Sys.getenv("FLOWGO_BRIDGE_R"))
x <- flowgo_input()
set.seed(flowgo_seed())
fit <- kmeans(x, as.integer(flowgo_option("k")))
flowgo_output(data.frame(KMeans_cluster = fit$cluster))
```

Write one row per input row, in the same order. `NaN`, `NA` or an empty cell
means no value. Use the seed for every random choice: FlowGo runs a plugin
again with the same events and seed when its results have left the cache, and
expects the same answer.

Without the bridge, read the paths from the environment: `FLOWGO_INPUT`
(CSV with a header of parameter names), `FLOWGO_OUTPUT` (CSV to write),
`FLOWGO_REQUEST` (JSON with the inputs, options and seed), `FLOWGO_SEED` and
`FLOWGO_OPTION_<NAME>` for each option. Print `progress STEP OF` on standard
output to show progress. When a run fails, FlowGo shows the end of what the
plugin wrote to standard error.
