---
name: flowgo-layouts
description: Make a page of plots or a plate's heat map.
---
# Make layouts and heat maps

Use this when the person wants plots on a page, histograms laid over each other, a picture of a whole plate, or one number for every well. Gate the samples first if the plots are of a population. FlowGo sets the sizes, places and colors. You say what to draw.

## Steps for a layout

1. Pick the samples: `plate: "<plate>"`, `group: <id>`, `name_contains: "<text>"` or `samples: [<ids>]`. Below, PICK stands for that argument.
2. Choose the arrangement from what the person asked:
   - Compare a few samples in one plot: `arrange: "overlay"`. It holds up to 12 samples and only histograms, so give no `y`.
   - One plot for each sample, side by side: `arrange: "grid"`.
   - Compare what the wells hold, for a whole plate: see the steps for overlays by condition.
   - The whole plate, each plot at the place of its well: `arrange: "plate"`.
3. Call `make_layout` with PICK, `arrange`, `name`, and `x` as the parameter's name or label, such as `x: "PE"`. Add `y` for a dot plot. Add `population` as the whole path, such as `population: "Cells/Single Cells/Live"`, as `plate_gates` shows it. The plots show the gates drawn out of that population on the same parameters, with the percentages of the gating tree. So to show how a gate was drawn, give the population above it: `population: "Cells"` shows the Single Cells gate. Add `gates: false` only when the person wants plain plots. Keep the number it gives as `layout`.
4. Read `without_the_population`: those samples are not on the page. Tell the person which.
5. Call `show_layout` with `id: <layout>` and read `warnings` and `plots_with_gates`. If the person wanted gates and it is 0, the population has no gates on those parameters: check `plate_gates` for the population above the gate and its parameters. If you can see pictures, check that every plot has events in it.
6. To save it, ask for the path unless the person gave one, and call `export_layout` with `id: <layout>` and `path`, a full path ending in `.pdf`, `.png`, `.svg`, `.jpg` or `.pptx`.

## Steps for overlays by condition

Use this when the person wants stains, doses or treatments compared for a whole plate, such as every stain laid over the others for each cell line.

1. The wells need a plate map. Call `list_samples` with PICK and `fields: ["plate_map"]` to see its columns. If there is none, use the skill `flowgo-plate-map` first.
2. Call `overlay_conditions` with PICK, `x`, `population`, `curves_by` as the column whose values are the curves, and `plots_by` as the column that gets a plot for each value, such as `curves_by: "Stain"`, `plots_by: ["Cell line"]`. Name a second column in `plots_by` for a table of plots.
3. Give `control` only when the person said which value is the control, such as an isotype. It is drawn in grey behind the others.
4. Read `notes` and tell the person each one: wells that were left out, curves of few events, and what else differs between curves of one color. If something else differs, offer to add that column to `plots_by`.
5. Call `show_layout` and save it as in the steps above.

## Steps to change a layout

1. Call `list_layouts` for its number unless you have it, then `show_layout` with `id: <layout>`. `plots` gives the number of each plot and what it shows.
2. Call `change_layout` with `id: <layout>` and only what should change: `x`, `y`, `population`, `gates`, `count_axis`, `name`, `add_samples`, `remove_samples`, `remove_plots`, `columns` or `arrange`. It holds for every plot. For some of them, add `plots: [<numbers>]`. For histograms instead of dot plots, give `y: "none"`.
3. Read `without_the_population`: those samples left the page. Tell the person which.
4. Call `show_layout` again and check it as above. If it is not what the person wanted, call `undo`.

## Steps to repeat a layout over samples

Use this when the person wants the same page for every sample, such as a gating strategy or one sample against a control.

1. Start from a layout of one sample. The person may have one; `list_layouts` shows them. Otherwise call `make_layout` with `samples: [<one id>]`.
2. If a control should be on every page, such as an unstained sample, call `change_layout` with `add_samples: [<control>]` and `controls: [<control>]`.
3. Call `show_layout` with `id: <layout>` and `sample: <another sample>`. It shows that sample's page.
4. Ask for the path unless the person gave one, and call `repeat_layout` with `id: <layout>`, PICK and `path`. A path ending in `.pdf` or `.pptx` puts all pages in one file. Add `arrange: "grid"` when the person wants the samples side by side.
5. Tell the person how many pages were written, where, and what `warnings` says.

## Steps for a heat map

1. Pick the samples of one plate, as above.
2. Call `heat_map` with PICK, `stat`, `population`, and `parameter` when the statistic is of a stain. Common ones: `stat: "freq_parent"` for a percentage, `stat: "median"` with `parameter: "PE"` for a stain.
3. Report `lowest`, `highest` and what the person asked about, with their wells. A null is an empty well or one without a value: `problems` says why. If `left_out_same_well` is there, more than one plate was picked: pick one and call it again.
4. Tell the person that the same map is in FlowGo under Analyze, Heat map, in color.
5. To save it as a picture, ask for the path unless the person gave one, and call `export_heat_map` with the same PICK, `stat`, `population` and `parameter`, and `path`, a full path ending in `.png`, `.pdf`, `.svg`, `.jpg` or `.pptx`. Tell the person what `warnings` says. Give `colors` only when the person asks for other colors.

## Do not

- Do not write positions or sizes yourself. If a page is not what the person wants, call `change_layout`, or let them arrange it under Layouts.
- Do not work out averages, ratios or fold changes from a heat map yourself. Use `results_table` or a formula column.
