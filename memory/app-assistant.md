# AI assistant and tool server (MCP) (PR 67, 70, 90, 107)

- User guide: docs/assistant.md. Code: crates/flowgo-app/src/assistant/ (tools.rs: the tool list; plates.rs: the tools for whole plates; steps.rs and skills.rs: assistant-skills.md; qfacs.rs: app-qfacs.md; workspaces.rs: assistant-workspaces.md; layouts.rs, change_layout.rs: app-layouts-agent.md; mcp.rs, server.rs, client.rs). Commands assistant.get, set, activity, chat, tools; settings in <data_dir>/assistant.json.
- Tool server: MCP Streamable HTTP on the local machine; bearer token required; refuses web pages and other host names; off by default. The Tauri shell and devhost start it with `assistant::server::serve`.
- Panel modes: agent (default) talks to a local Hermes Agent API server; direct sends the tools to a plain OpenAI-compatible server and runs the tool calls itself, up to 24 rounds per message. Only http:// addresses are allowed.
- Held until the person says yes (confirmed: true): remove_gates, apply_group_gates, copy_gates without keep, an export or save that would overwrite a file (repeat_layout works out its pages' names itself), opening or making a workspace while another is open, and a matrix that takes away parameters gates use (gate-journal.md).
- Claude Code and Claude Desktop use the same tool server; assistant.get returns the command and the config snippet. Claude Desktop goes through mcp-remote, with the whole header in the env variable FLOWGO_AUTH so Windows keeps it in one piece.
- `tools_meet_claudes_rules` (crates/flowgo-app/tests/assistant.rs) checks all tool names and object schemas.
- Not tested against a real Hermes install, the real Claude Desktop app or on Windows. No cloud model in the in-app chat panel, since it would send lab data out.

## Whole plates (plates.rs)
- Replies are tables: `columns`, then one short row per sample. A page ends at `limit` rows or at 18,000 characters, whichever comes first, and `next_offset` starts the next one, so no reply is cut in the middle (`shorten` at 24,000 stays as the last resort). Keep a new list tool on `page` and `fitting`.
- `samples`, `plate`, `group` and `name_contains` pick samples in list_samples, plate_gates, auto_gate_samples, apply_compensation, assign_compensation and compensation_channels (`pick`). `plate` is the file's own plate keyword, which an instrument may give the same value on every plate; then `name_contains` or a group tells plates apart.
- propose_controls and unmix_plate do a plate's unmixing in two calls, or one when a control map exists (unmix-plate.md). unmix_plate needs the plate picked, so that it never unmixes a whole workspace by default.
- preview_compensation gives notes and quality figures but not the spectra or the matrix's values. apply_compensation builds the matrix again from the same controls, so the values never pass through a model that could change one. It costs a second build.
- show_plot answers with a PNG as MCP image content (command `plot.picture`, picture.rs), drawn by the layout engine from the counts and scales of `plot.frame`. It draws the gates directly under the shown population and lists those it could not draw. In the panel's direct mode the model gets the text only.
- begin_job and end_job: the edits of an assistant's tools in between are one undo step (workspace-journal.md). An edit by the person in between is a step of its own and splits the job. A job ends by itself after 15 minutes without a tool call.
- `crates/flowgo-app/tests/assistant_plates.rs` runs a made-up 96-well plate from raw files to an exported table.
- show_math gives the formula, inputs and steps of one statistic (show-math.md), show_event_math those of one event's compensated or unmixed value, explain_gate the rule behind an automatic gate (auto-gate-record.md). There is none for a table cell.
- Not built: tools for LEGENDplex; a cancel for a long tool call.
