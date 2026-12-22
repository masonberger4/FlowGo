# Layouts through FlowJo files (PR 32, 33)

- Code: `flowgo_wsp::layout`; crates/flowgo-app/src/flowjo/layouts.rs (journal kind "flowjo.layout"; an untouched layout stays byte-identical on save).
- FlowJo opens a workspace with a changed, an untouched and a FlowGo-made layout without warnings and draws all three right.
- Measured: a plot's size is scaleH and scaleV times 256 points, and FlowJo ignores the WindowPosition size on open; a text box is a StyledText with escaped HTML in Content; FlowJo adds FigColorLegend itself, numbers z in tens, and keeps the sampleGMID FlowGo wrote; positions count from the printable area (imageableX and Y 72), not the sheet.
- Open: the page origin choice; shapes, images and tables on layouts are unknown.
- Text boxes: app-flowjo-text-boxes.md.
