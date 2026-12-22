# Gating tree and statistics panels (app/src/ui; PR 20)

- GateTreePanel.tsx, StatsPanel.tsx and helpers, app/src/styles/panels.css, app/e2e/tree.spec.ts. store.ts has copyGatesTo(ids); loadTree keeps the picked and shown populations by id within one sample. Detail: app/README.md, "The gating tree and statistics panels".
- The chosen statistics parameters are kept by name in local storage, not in the workspace.
- Rename and delete act on the picked population, from the panel head, keys or right-click. There is no delete button on a row: one shown on hover deleted a population by accident in a test.

## Lessons
- A stylesheet imported by a component loads before app.css (main.tsx imports App first), so an override must win by selector.
- Browser test files share one engine and run in name order, so a new spec makes its own workspace with workspace.create and closes it at the end.
