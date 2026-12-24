# The Assistant

FlowGo can be worked by an AI agent. Everything stays on this computer: the
agent reaches FlowGo through a tool server on 127.0.0.1, and FlowGo reaches
the model through an address you give it.

Open it with the **Assistant** button in the top bar. Ask for work in plain
words, such as "gate single live cells on every sample of plate 1, then make
a table of % CD45+ per well". Each step the agent takes shows in the panel
and happens in the workspace as an ordinary edit: it is on screen, on the
Undo list and saved with the workspace. Steps that remove gates, replace a
sample's gates or overwrite a file are held back until you say yes. So is a
matrix that would leave gates without the parameter they are on.

An agent can name a job of several steps, such as "Unmix and gate plate 1".
All of it is then one entry on the Undo list, and one Undo takes it back. It
can also build a compensation or unmixing matrix from control wells, see a
whole plate's gates at once, and look at a plot to check a result.

It can open a workspace, or make a new one, also from a FlowJo `.wsp` file.
If another workspace is open, the agent must ask you first. Nothing is lost:
FlowGo saves every edit as you make it, so the workspace that was open is as
you left it, with its Undo list, and you can open it again. FlowGo says so
on screen when the workspace changes.

It can also make layouts: histograms of a few samples laid over each other,
one plot per sample in a grid, or a whole plate with each plot at the place
of its well. The plots show the gates drawn on those parameters, with the
percentages of the gating tree. It can change a layout afterwards, its own or
yours: other parameters, another population, samples more or fewer. And it can
repeat a layout of one sample over a plate or a group, a page or a tile for
each, as FlowJo's batch does. It can also read a plate's heat map, one number per well.

To unmix a plate in one step, tell the agent which wells are the controls
and what each is for. Several wells may carry the same stain: FlowGo grades
each one, uses the good ones that agree, and says plainly when a control is
weak or poor. Ask it to keep the wells as a control map, and the next plate
with the same layout needs only the map's name. If your samples carry a
live/dead dye, name the wells that have only that dye as well, so that its
light is kept out of the other stains.

## Skills

FlowGo comes with written procedures for whole jobs, so that a small local
model can do them too:

- **Raw plate to results**: unmix, gate, table, check, export.
- **Unmix a plate** from its control wells.
- **Gate a plate**: cells, single cells and live cells.
- **Build a results table**.
- **Check a plate**: what a person should look at, with the reasons.
- **Make layouts and heat maps**: a page of plots, the same page for every
  sample, or one number per well.
- **Run qFACS**: antigens per cell from PE beads, from your setup workbook to the
  results workbook. You draw the four bead gates yourself.

In them the agent runs the steps and FlowGo makes the choices, such as the
axes of each gate and the columns of the table. The same plate then gives the
same numbers whichever model did the work. A connected agent finds the skills
by itself (the `read_skill` tool, or MCP prompts in clients that show them).
If your agent keeps its skills in a folder, use **Assistant → Settings →
Save skill files…**. FlowGo writes a folder `flowgo-skills-<version>`. For
Hermes Agent, copy the folders inside it to `~/.hermes/skills/`, on the
computer Hermes runs on. Save them again after updating FlowGo.

## What an agent sees

The agent never gets events. Its tools hand out counts, statistics, names,
ids and pictures of plots, so a local model's context stays small.

## With Hermes Agent

1. In FlowGo, open **Assistant → Settings** and tick **Let agents on this
   computer work in FlowGo**. The panel shows the lines to add to Hermes:

   ```yaml
   mcp_servers:
     flowgo:
       url: "http://127.0.0.1:4370/mcp"
       headers:
         Authorization: "Bearer <token from FlowGo>"
       timeout: 600
   ```

   Add them to `~/.hermes/config.yaml` and run `/reload-mcp` in Hermes (or
   restart it). `/tools` then lists FlowGo's tools. Hermes, in the terminal
   or any of its chat platforms, can now work the workspace open in FlowGo.

2. To talk to Hermes from FlowGo's panel, turn on Hermes's API server in
   `~/.hermes/.env`:

   ```sh
   API_SERVER_ENABLED=true
   API_SERVER_KEY=<a long random string>
   ```

   and run `hermes gateway`. In FlowGo's Assistant settings choose **An
   agent**, keep the address `http://127.0.0.1:8642/v1` and model
   `hermes-agent`, and paste the key. Hermes runs your model (for example
   Qwen) and calls FlowGo's tools itself.

## With Claude Code or Claude Desktop

Claude works FlowGo through the same tool server. In FlowGo open
**Assistant → Settings**, tick **Let agents on this computer work in
FlowGo**, and pick Claude under **Connect**. The panel shows the exact lines
with your token; **Copy** copies them. FlowGo must be open, with the box
ticked, while Claude works in it.

- **Claude Code**: run the command once in a terminal:

  ```sh
  claude mcp add --transport http --scope user flowgo http://127.0.0.1:4370/mcp --header "Authorization: Bearer <token from FlowGo>"
  ```

  `claude mcp list` then shows `flowgo` as connected, and `/mcp` inside
  Claude Code lists its tools.

- **Claude Desktop**: open **Settings → Developer → Edit Config** and add
  the `flowgo` entry to `mcpServers` in `claude_desktop_config.json`, then
  restart Claude Desktop. Claude Desktop starts local servers as programs, so
  the entry runs the `mcp-remote` bridge, which needs Node.js:

  ```json
  {
    "mcpServers": {
      "flowgo": {
        "command": "npx",
        "args": ["-y", "mcp-remote", "http://127.0.0.1:4370/mcp", "--header", "Authorization:${FLOWGO_AUTH}"],
        "env": { "FLOWGO_AUTH": "Bearer <token from FlowGo>" }
      }
    }
  }
  ```

  The token sits in `env` so that Windows keeps the header in one piece.

Claude runs in Anthropic's cloud, so what FlowGo's tools hand out (sample
names, keywords, counts, statistics and pictures of plots, never event data)
goes to Claude, unlike with a local model. **New token** cuts off every connected agent until you
paste the new lines.

## With a model server only

Ollama, LM Studio, llama.cpp's server and vLLM all speak the same
OpenAI-style API. Choose **A model server** in the settings, set its address
(Ollama: `http://127.0.0.1:11434/v1`, LM Studio: `http://127.0.0.1:1234/v1`)
and the model's name. FlowGo then sends the tools with each message and runs
the model's tool calls itself, up to 24 rounds per message. A model with
good tool calling of about 30B parameters or more handles multi-step plate
work best.

## For developers

The engine side is `crates/flowgo-app/src/assistant`: `tools.rs` (the tool
list), `plates.rs` (the tools for whole plates), `steps.rs` (the tools that do one
whole step of a plate), `qfacs.rs` (the qFACS tools), `workspaces.rs` (opening and making
workspaces), `layouts.rs` (layouts and the heat map), `skills.rs` (serves `crates/flowgo-app/skills`), `mcp.rs` (MCP's JSON-RPC
messages), `server.rs` (MCP over HTTP: POST `/mcp`, JSON replies, bearer
token, refuses web-page origins and other host names), `client.rs` (the
panel's HTTP client) and `mod.rs` (settings in `assistant.json`, the activity
list, `assistant.chat`). The interface is `app/src/state/assistant.ts` and
`app/src/ui/assistant/Assistant.tsx`. While the tool server is on, the
interface asks for new steps every second and catches up with the
workspace when there are any.
