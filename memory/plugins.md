# Plugin interface (crates/flowgo-plugin; PR 62)

- Author guide: crates/flowgo-plugin/README.md. A plugin is a folder in <data_dir>/plugins with plugin.json (runtime python, r or command; declared outputs and options). FlowGo writes input.csv and request.json, runs it in its own process and reads output.csv.
- Outputs are stored as embed.rs runs ("method": "plugin"), so they behave like t-SNE results: undo, remove, recompute from the seed. Command plugins.list.
- A crash, timeout or bad output fails only that run and shows the end of the plugin's stderr; stopping a run kills the process. The R test is skipped when Rscript is missing, so no R run has been tested in CI.
- Choices: plugins get compensated linear values by default; the manifest can ask for scaled values. FlowJo's Java plugins are not supported.
