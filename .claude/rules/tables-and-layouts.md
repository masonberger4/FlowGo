---
paths:
  - "crates/flowgo-table/**"
  - "crates/flowgo-layout/**"
  - "crates/flowgo-app/src/tables.rs"
  - "crates/flowgo-app/src/conditions.rs"
  - "crates/flowgo-app/src/off_scale_results.rs"
  - "crates/flowgo-app/src/layout.rs"
  - "crates/flowgo-app/src/overlays.rs"
  - "crates/flowgo-app/src/page_data.rs"
  - "crates/flowgo-app/src/page_titles.rs"
  - "crates/flowgo-app/src/assistant/layouts.rs"
  - "crates/flowgo-app/src/assistant/change_layout.rs"
  - "crates/flowgo-app/src/templates.rs"
  - "crates/flowgo-app/src/template_layouts.rs"
  - "app/src/ui/tables/**"
  - "app/src/ui/layouts/**"
  - "app/src/ui/heatmap/**"
  - "app/src/state/tables.ts"
  - "app/src/state/conditions.ts"
  - "app/src/state/offScale.ts"
  - "app/src/state/layouts.ts"
  - "app/src/state/heatmap.ts"
  - "app/src/state/templates.ts"
---

# Tables, layouts, heat maps and templates

Notes in `memory/`. Read the ones that bear on your task:

- `table-export.md`, `flowjo-table-export.md`: table export and FlowJo's format
- `app-tables.md`, `app-tables-formulas.md`, `app-tables-tableau.md`: the table editor, formulas and Tableau
- `app-conditions.md`: one table row per condition, against a control
- `off-scale-results.md`: medians and ratios marked as limits (≥, ≤, ~) because of saturated cells
- `percent-positive.md`: percent positive beside the median, against the same control
- `show-math.md`: the math behind a table cell, and the pattern for other numbers
- `layout-engine.md`: drawing and exporting layouts
- `layout-limits.md`: how large a layout can be, its speed, and the data a page keeps
- `app-layouts.md`: the layouts screen
- `app-overlays.md`: overlays by condition, from the plate map
- `app-layouts-agent.md`: layouts made, changed and repeated through the connection
- `app-heatmap.md`: plate heat maps
- `app-templates.md`: workspace templates
