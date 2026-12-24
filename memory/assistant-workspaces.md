# An assistant opens or makes a workspace: `$workspace`, `other_workspace` (PR 111)

- Tools list_workspaces, open_workspace, create_workspace (assistant/workspaces.rs). create_workspace also brings in a FlowJo .wsp (`from_flowjo`), through `flowjo_import` with a target.
- A workspace has no save step, so closing one loses only what is on the screen and not stored: a matrix preview, the last qFACS and LEGENDplex run. Closing one therefore waits for the person's yes. A step that would fail anyway (no such file, the name is taken) says so at once and asks nobody. While t-SNE, UMAP or FlowSOM runs, the switch is refused: the run would be lost.

## Why a switch needed more than that
Sample ids start again in every workspace. Before this, whatever was meant for one workspace and arrived after a switch landed in the other, on a sample with the same number. Three guards:
1. **The screen.** The interface sends `$workspace`, the path on screen, with every command (app/src/host/workspace.ts). `dispatch` takes it off. When another workspace is open, edits, exports and reads of a sample fail with `other_workspace`. The window learns of a switch up to a second later, from its poll of assistant.activity.
2. **A long command.** `in_workspace` (session.rs) keeps the number of the workspace a command began with in a thread-local. `run` (every edit) and `sampled` (every read of a sample) check it. An edit that does not go through `run`, or a command that writes a file and is not in `writes_file` (api.rs), has no guard: **add new ones there.** Work on another thread has none either.
3. **The agent.** When the person switched since the agent's last call, its next call is refused once and its open job ends. A yes to closing one workspace does not count for the next.

- `Store.sync` does not move the screen while an action runs (`busy`): a save dialog open during a switch would else write the new workspace under the old one's name.
- A message says which workspace is open now and stays until it is dismissed.
- A workspace that an agent made from a .wsp is not marked as saved for FlowJo, so closing the app does not ask about it.
- Checked in crates/flowgo-app/tests/assistant_workspaces.rs and e2e/assistant.spec.ts. Not run on Windows or with a real agent.
