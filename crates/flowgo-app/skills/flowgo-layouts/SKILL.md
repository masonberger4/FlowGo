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
   - The whole plate, each plot at the place of its well: `arrange: "plate"`.
3. Call `make_layout` with PICK, `arrange`, `name`, and `x` as the parameter's name or label, such as `x: "PE"`. Add `y` for a dot plot. Add `population` as the whole path, such as `population: "Cells/Single Cells/Live"`, as `plate_gates` shows it. The plots show the gates drawn out of that population on the same parameters, with the percentages of the gating tree. So to show how a gate was drawn, give the population above it: `population: "Cells"` shows the Single Cells gate. Add `gates: false` only when the person wants plain plots. Keep the number it gives as `layout`.
4. Read `without_the_population`: those samples are not on the page. Tell the person which.
5. Call `show_layout` with `id: <layout>` and read `warnings` and `plots_with_gates`. If the person wanted gates and it is 0, the population has no gates on those parameters: check `plate_gates` for the population above the gate and its parameters. If you can see pictures, check that every plot has events in it.
6. To save it, ask for the path unless the person gave one, and call `export_layout` with `id: <layout>` and `path`, a full path ending in `.pdf`, `.png`, `.svg`, `.jpg` or `.pptx`.

## Steps for a heat map

1. Pick the samples of one plate, as above.
2. Call `heat_map` with PICK, `stat`, `population`, and `parameter` when the statistic is of a stain. Common ones: `stat: "freq_parent"` for a percentage, `stat: "median"` with `parameter: "PE"` for a stain.
3. Report `lowest`, `highest` and what the person asked about, with their wells. A null is an empty well or one without a value: `problems` says why. If `left_out_same_well` is there, more than one plate was picked: pick one and call it again.
4. Tell the person that the same map is in FlowGo under Analyze, Heat map, in color.
5. To save it as a picture, ask for the path unless the person gave one, and call `export_heat_map` with the same PICK, `stat`, `population` and `parameter`, and `path`, a full path ending in `.png`, `.pdf`, `.svg`, `.jpg` or `.pptx`. Tell the person what `warnings` says. Give `colors` only when the person asks for other colors.

## Do not

- Do not write positions or sizes yourself. If a page is not what the person wants, call `undo` and `make_layout` again, or let them arrange it under Layouts.
- Do not work out averages, ratios or fold changes from a heat map yourself. Use `results_table` or a formula column.
