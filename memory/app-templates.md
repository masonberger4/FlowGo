# Workspace templates (PR 58, 65)

- templates.save {path} and templates.create {template, path} in crates/flowgo-app/src/templates.rs; extension "flowgot". Any .flowgo works as a template. Interface: app/src/state/templates.ts.
- Kept: groups (rules only), group trees, all matrices, derived parameters, layouts. Where a group's gate came from is kept without sample names (auto-gate-record.md). Dropped: samples, sample trees, keyword edits, embeddings, comp.setup, flowjo.* links, tables. Ids are copied unchanged and the new file's id counter is moved past the highest.
- Starting from a template is one undo step; samples added later join live groups through JoinLiveGroups.
- Layouts (template_layouts.rs): stored under kind "template_layout" with no samples; each layer names a role (a sample it showed plus the first live rule-based group holding it) and its population as a name path. When samples are added, PlaceTemplateLayouts gives each role a sample from its group that has the role's populations, preferring a different sample per role; a layout waits until every role can be filled. This rule is FlowGo's own, not checked against FlowJo.
- Known gap: the groups panel stays hidden in a workspace with no samples.
- Unverified: whether FlowJo .wspt files can be read or written.
