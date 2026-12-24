# Layout engine (crates/flowgo-layout; PR 27, 46, 59, 63)

- Modules model, scene, render; tiny-skia, ttf-parser, png; Liberation Sans Regular embedded, licence in assets/. App commands layouts.list, create, update, remove, render, export, batch in crates/flowgo-app/src/layout.rs; stress example crates/flowgo-app/examples/layoutbench.rs.
- Stored form: one journal object of kind "layout" per layout, holding its items. A layer names sample id, population id and colour; a plot names parameters by short name.
- Measured (4-core cloud container, synthetic data; measure again before reuse): 10 pages x 10 overlay plots x 8 layers over 8 samples of 1M events at 300 dpi took 5.9 s; peak memory 391 MiB, of which 384 MiB is the event cache.
- Lesson: tiny-skia smooths shapes cut by the pixmap edge differently, so band rendering draws 4 spare rows above and below each band; bands then match a single pass to within 16 of 255 in a handful of pixels.
- Choices: default y axis Normalized To Mode; 256 bins with light smoothing; density plots show the first layer only, 128 bins; export default 300 dpi, range 36 to 1200; legend under the plot.
- Gate labels (`place_label`): inside the gate where most of it stays free, above a small one so that its events stay in sight, never over another label while there is room. Only a name is cut, never a share.

## Export formats
- The format comes from the extension (.png, .svg, .pdf, .pptx, .jpg, .jpeg; others refused).
- SVG and PDF (vector.rs): render_svg, render_pdf, PdfWriter. render.rs draws through a crate-private Painter trait shared by all. Text as font outlines; a density plot as one unsmoothed image of its bins; a page at most 14,400 points a side.
- PowerPoint (pptx.rs, Deck): each page is drawn by render_png and streamed into a stored ZIP, so memory is one band whatever the slide count. Limits: 20,000 slides, 4 GB, no ZIP64. Slide size is the page size, held to PowerPoint's 1 to 56 inch range. Opens in python-pptx and LibreOffice; not tried in PowerPoint itself.
- JPEG (jpeg.rs): own baseline encoder, 8 rows at a time, quality 92 fixed, 4:4:4 colour. Tests decode with jpeg-decoder.

## FlowJo .wsp layouts, as measured in FlowJo 10.10.1 files
- LayoutEditor/Layout holds PrintLayout (points, 612 by 792), PageSection, Iteration, BatchSettings and FigList. FigList children seen are ChartData, FigColorLegend and StyledText.
- ChartData x and y are page points. A layer is PopModelList/DataLayer (sampleID, path) with LegendSpec (color, text, chartFill, lineWeight, lineStyle, control). The y Axis has auto="auto" (Count) or "modal".
- Only histogram charts with iterationType OFF were seen, so other plot types and iterating layouts are unmeasured.
- Unverified: how FlowJo places a chart's legend (the stored Legend WindowPosition does not match where FlowJo draws it, below the plot); the element names of shape, image and table figures.
