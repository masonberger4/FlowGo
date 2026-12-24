# Plate map: paste or import what each well holds (cell line, stain, dose)

- Code: crates/flowgo-app/src/platemap_read.rs (text, CSV or Excel to entries, knows no workspace), platemap.rs (entries to samples; commands platemap.read, platemap.apply, platemap.write), assistant/platemap.rs (read_plate_map, apply_plate_map, write_plate_list; skill flowgo-plate-map). Interface: app/src/state/platemap.ts, app/src/ui/keywords/PlateMap.tsx, styles/platemap.css. Tests: crates/flowgo-app/tests/platemap.rs, app/e2e/platemap.spec.ts.
- Each column becomes an edited keyword (app-keywords.md), so groups by keyword, table columns, results_table and Save for FlowJo have it without code of their own. No list of a workspace's plate-map columns is stored: `label_names` gathers them from the samples, in alphabetical order.
- Shapes: a list with a heading for the well (or Row and Column, or File name), and plate layouts (numbers along the top, letters down the side; the title is in the corner or up to two lines above). Merged cells count for every well they cover. One sheet at a time.

## Which sample a line means
- Never guessed. A well that several samples have, or two lines that disagree about one sample, is a problem, and a map with a problem changes nothing. "Every plate has this layout" (`every_plate`) is the way to say that several plates are meant.
- A Plate column is looked for in groups' names, file names, folders and the files' plate keyword; the place that gives the most lines exactly one sample wins, and the notes name it. **The keyword counts only when no two samples of the workspace share keyword and well**: A8 files can carry the same $PLATEID on every plate, and then lines of plate 1 would land on plate 2.
- A file name that one sample alone has decides by itself, whatever the Plate column says. The list that platemap.write makes relies on it, and writes the folder as the plate when files share names.
- A map with a single plate that no sample names goes by wells alone, and says so.

## Choices
- A listed well with an empty cell loses the value set before; the preview counts these. A well that is not listed keeps its values.
- Numbers are kept as Excel shows them at 15 digits, dates as YYYY-MM-DD. A number format such as 10% is not followed: the cell reads 0.1. CSV that is not UTF-8 is read as Windows-1252, for the µ.
- The sample list has a second line per sample once one of the listed samples holds something, and filters by it.
- Checked on 272 A8 wells of four plates against their own table (private, December 2026): every value right, also after a trip through the list to fill in; 0.1 s in a debug build.

## Not built
- Overlays by condition (results by condition: app-conditions.md); several sheets in one go; layouts of one column; coloring the heat map by a plate-map column; reading a map back from a FlowJo workspace (app-keywords.md). propose_controls does not look at a plate map's stains. How FlowJo's own plate and annotation tools compare is unverified.
