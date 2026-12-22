# Sample groups in the app (PR 26)

- What a group is and what the panel does: app/README.md, "Sample groups". Engine: crates/flowgo-app/src/groups.rs (kind "group", gates in tree "group:<id>"; commands groups.list, keywords, create, update, remove, add_samples, remove_samples, by_keyword, apply). Interface: app/src/ui/groups/GroupsPanel.tsx, app/src/state/groups.ts; SampleList.tsx hosts the panel.
- `Session::add_samples` batches AddSamples with JoinLiveGroups when any group exists, so the step kind is then "batch".
- FlowJo's documentation: "Create Group from Keyword Value" makes one group per value of a keyword (https://docs.flowjo.com/flowjo/workspaces-and-samples/ws-groups/ws-grouphints/). The group dialog has Live Group and Synchronize Gates, and a gate changed on a sample loses the group's colour and style (https://docs.flowjo.com/flowjo/workspaces-and-samples/ws-groups/ws-groupdialog/).
- Choices: "All Samples" is not stored; apply replaces a member's gates (CopyTree) instead of merging by name path; no mark on a gate that differs from its group's; a non-live group freezes its rule matches into the hand-picked list; a sample that lacks the keyword fits no rule, negative ones included.
- Not built: rules on keywords outside KEPT_KEYWORDS (sample.rs), editing rules in the interface, applying gates merged by name.
- Synchronized gates: app-sync-gates.md. Groups in FlowJo files: app-flowjo-groups.md.
