# Layouts through the connection: made, changed, repeated by an agent (make_layout, change_layout, repeat_layout)

## Made (make_layout, show_layout, list_layouts; PR 111)
- assistant/layouts.rs. The agent names samples, a population path and parameters (a name or a label; a label that a detector and its unmixed result share means the result). FlowGo sets the rest: overlay (at most 12 histograms), grid, or plate (each plot at its well, empty leading rows and columns dropped), at most 96 plots. The page grows past Letter from four columns on. One undo step (`create_filled_layout`).
- show_layout gives plots_with_gates, so that a model that cannot see the picture notices when the population asked for has no gates on those parameters.
- list_layouts tells what is on each page and not its items: a plate's page has two hundred, and the reply was cut in the middle.

## Changed and repeated (change_layout, repeat_layout)
- assistant/change_layout.rs. Nothing stored says how a page was arranged or which text is a plot's title. FlowGo finds out by setting the page out again as a plate and as a grid and comparing: only a page that still stands that way closes up when plots come or go. On any other, nothing moves unless `arrange` or `columns` is given. **So a change of the sizes in assistant/layouts.rs makes older pages count as arranged by a person.**
- A title is known by its place above the plot, or by its words. Words the person wrote stay; the sample's name is cut anew for the new width.
- repeat_layout refuses a page whose plots or curves would all become the same sample (a grid of several samples). Samples that stay are marked with `controls` of change_layout, the layer's stored control flag.
- Held for the person's yes when a page's file exists. The names are worked out before drawing (`batch_replaces`); for a grid any file named like one of its sheets counts. The screen's batch does not ask about numbered files.
- Not built for an agent: removing a layout, colours, headings, moving one plot.
