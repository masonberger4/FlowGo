# Open FlowJo workspace and Save for FlowJo (PR 21)

- Engine: crates/flowgo-app/src/flowjo; commands flowjo.inspect, flowjo.import (one undo step) and flowjo.save. Journal kinds "flowjo.origin" and "flowjo.sample" tie an imported sample to the .wsp, so a save starts from FlowJo's file. Interface: app/src/ui/flowjo, app/src/state/flowjo.ts.
- Tests: `cargo test -p flowgo-app --test flowjo`; app/e2e/workspace-flowjo.spec.ts. Private check: `FLOWGO_WSP=<wsp> [FLOWGO_FCS_DIRS=a:b] cargo test --release -p flowgo-app --test private_flowjo -- --nocapture`. Counts equal FlowJo's through the app and an unchanged save is identical.
- A changed population's statistics are written with value NaN.
- flowjo.save keeps the FlowJo file's groups as they are, drops removed samples from a group's sample ids and adds new samples to "All Samples". put_populations (import.rs) and nodes_of (export.rs) take a tree key so group gates can use them.
- Open: statistics are not imported; an ambiguous file match is left out with no chooser.
- Groups: app-flowjo-groups.md. Layouts: app-flowjo-layouts.md. Tables: app-tables.md.
