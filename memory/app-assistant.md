# AI assistant (PR 67, 70)

- User guide: docs/assistant.md. Code: crates/flowgo-app/src/assistant/ (tools.rs: 33 tools, each one dispatch command; mcp.rs, server.rs, client.rs). Commands assistant.get, set, activity, chat, tools; settings in <data_dir>/assistant.json.
- Tool server: MCP Streamable HTTP on the local machine; bearer token required; refuses web pages and other host names; off by default. The Tauri shell and devhost start it with `assistant::server::serve`.
- Panel modes: agent (default) talks to a local Hermes Agent API server; direct sends the tools to a plain OpenAI-compatible server and runs the tool calls itself, up to 24 rounds per message. Only http:// addresses are allowed.
- Held until the person says yes (confirmed: true): remove_gates, apply_group_gates, copy_gates without keep, and an export or save that would overwrite a file.
- Claude Code and Claude Desktop use the same tool server; assistant.get returns the command and the config snippet. Claude Desktop goes through mcp-remote, with the whole header in the env variable FLOWGO_AUTH so Windows keeps it in one piece.
- `tools_meet_claudes_rules` (crates/flowgo-app/tests/assistant.rs) checks all tool names and object schemas.
- Not tested against a real Hermes install, the real Claude Desktop app or on Windows. Each agent step is its own undo step, not grouped. No cloud model in the in-app chat panel, since it would send lab data out.
