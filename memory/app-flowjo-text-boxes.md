# Layout text boxes through FlowJo files (PR 34, 36)

- Code: crates/flowgo-layout/src/model.rs and render.rs, crates/flowgo-wsp/src/layout/text.rs, crates/flowgo-app/src/flowjo/layouts.rs (LayoutLink.texts), app/src/state/layouts.ts.
- StyledText Content is HTML escaped twice in the file; a line break inside the words is HTML white space. An unchanged save is identical; a moved text box changes 1 line.
- Measured in FlowJo 10 at 72 px per inch: FlowJo never wraps words in a text box; the box grows. Least box: longest line + 16 pt wide, lines x 1.42 letter heights + 16 pt high. Words start 8 pt inside. A text box with lineWeight="Normal" has a black line about 1.5 pt wide. FlowJo's line widths match Liberation Sans within 1 to 2 px.
- FlowGo follows this: optional border colour (lineWeight and stroke, "NoLine" when none), no wrapping, drawn size = max(stored, what the words need); "Add text" makes a box with a black line. Rich formatting is shown plain and kept in the file until the words change.
- Plots resized in FlowGo draw in FlowJo at the sizes written.
- `p` and `br` in Content are read as new lines (unverified).
- Unverified: a text box written with "NoLine" in FlowJo; whether FlowJo paints a text box's fill.
- Lesson: the first version wrapped words because the rule was guessed. Get a FlowJo screenshot before settling a drawing rule.
