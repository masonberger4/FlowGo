// The Assistant panel: a conversation with an AI agent that works the open
// workspace, the steps it takes, and where to point it at a model.

import { useEffect, useRef, useState } from "react";
import {
  type Activity,
  type AssistantStore,
  type AssistantView,
  assistantStore,
  useAssistantState,
} from "../../state/assistant";
import { useStore } from "../../state/store";

/** What each tool's step is called in the panel. */
const STEP_NAMES: Record<string, string> = {
  workspace_state: "Looked at the workspace",
  list_samples: "Listed the samples",
  sample_parameters: "Read a sample's parameters",
  sample_keywords: "Read keywords",
  gating_tree: "Read the gating tree",
  compute_stats: "Computed statistics",
  axis_scales: "Read axis scales",
  list_groups: "Listed groups",
  list_tables: "Listed tables",
  preview_table: "Filled in a table",
  list_layouts: "Listed layouts",
  list_compensation: "Listed compensation",
  history: "Read the undo history",
  add_samples: "Added samples",
  add_gate: "Drew a gate",
  edit_gates: "Moved gates",
  rename_gate: "Renamed a population",
  remove_gates: "Removed gates",
  copy_gates: "Copied gates",
  auto_gate_samples: "Gated samples automatically",
  set_axis_scale: "Set an axis scale",
  create_group: "Made a group",
  add_to_group: "Added samples to a group",
  group_by_keyword: "Grouped by keyword",
  apply_group_gates: "Applied a group's gates",
  set_keyword: "Set a keyword",
  create_table: "Made a table",
  update_table: "Changed a table",
  undo: "Undid a step",
  redo: "Redid a step",
  export_table: "Exported a table",
  export_layout: "Exported a layout",
  save_flowjo_workspace: "Saved a FlowJo workspace",
};

function stepName(step: Activity): string {
  return STEP_NAMES[step.tool] ?? step.tool.replaceAll("_", " ");
}

export function AssistantButton() {
  const store = useStore();
  const assistant = assistantStore(store);
  const { open } = useAssistantState(assistant);

  useEffect(() => {
    void assistant.start();
    return assistant.stop;
  }, [assistant]);

  return (
    <button
      type="button"
      className={open ? "button assistant-button on" : "button assistant-button"}
      aria-pressed={open}
      title="Ask the assistant to work on this workspace"
      onClick={assistant.toggle}
    >
      <span aria-hidden="true">✦</span>
      <span>Assistant</span>
    </button>
  );
}

export function AssistantPanel() {
  const store = useStore();
  const assistant = assistantStore(store);
  const { open, showSettings, view, items, waiting } = useAssistantState(assistant);
  const [draft, setDraft] = useState("");
  const end = useRef<HTMLDivElement>(null);

  useEffect(() => {
    end.current?.scrollIntoView?.({ block: "end" });
  }, [items.length, waiting]);

  if (!open) return null;

  const submit = () => {
    const text = draft;
    setDraft("");
    void assistant.send(text);
  };

  return (
    <aside className="assistant-panel" aria-label="Assistant">
      <header className="assistant-head">
        <strong>Assistant</strong>
        <span className="assistant-model" title={view?.settings.chat_url}>
          {view ? (view.settings.mode === "agent" ? `Agent · ${view.settings.model}` : `Model · ${view.settings.model}`) : ""}
        </span>
        <button type="button" className="button quiet" onClick={assistant.toggleSettings} aria-pressed={showSettings}>
          Settings
        </button>
        <button type="button" className="button quiet" onClick={assistant.close} aria-label="Close the assistant">
          ✕
        </button>
      </header>
      {showSettings && view ? (
        <Settings view={view} assistant={assistant} />
      ) : (
        <>
          <div className="assistant-log" role="log" aria-live="polite">
            {items.length === 0 && (
              <p className="assistant-hint">
                Ask for work on this workspace, such as “gate single live cells on every sample, then make a table of % CD45+
                per well”. Each step shows here and is on the Undo list.
              </p>
            )}
            {items.map((item, i) =>
              item.kind === "step" ? (
                <div
                  key={i}
                  className={item.step.held ? "assistant-step held" : item.step.error ? "assistant-step failed" : "assistant-step"}
                  title={item.step.summary}
                >
                  <span aria-hidden="true">{item.step.held ? "⏸" : item.step.error ? "✕" : "✓"}</span>
                  {stepName(item.step)}
                  {item.step.held && <em> needs your OK</em>}
                </div>
              ) : (
                <div key={i} className={`assistant-message ${item.kind}`}>
                  {item.text}
                </div>
              ),
            )}
            {waiting && <div className="assistant-working">Working…</div>}
            <div ref={end} />
          </div>
          <form
            className="assistant-input"
            onSubmit={(event) => {
              event.preventDefault();
              submit();
            }}
          >
            <textarea
              aria-label="Message to the assistant"
              placeholder={waiting ? "The assistant is working…" : "Ask the assistant…"}
              value={draft}
              rows={3}
              onChange={(event) => setDraft(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.shiftKey) {
                  event.preventDefault();
                  submit();
                }
              }}
            />
            <div className="assistant-actions">
              <button type="button" className="button quiet" onClick={assistant.clear} disabled={waiting || items.length === 0}>
                New conversation
              </button>
              <button type="submit" className="button primary" disabled={waiting || draft.trim() === ""}>
                Send
              </button>
            </div>
          </form>
        </>
      )}
    </aside>
  );
}

function Settings({ view, assistant }: { view: AssistantView; assistant: AssistantStore }) {
  const { settings, server } = view;
  const [url, setUrl] = useState(settings.chat_url);
  const [model, setModel] = useState(settings.model);
  const [key, setKey] = useState(settings.api_key);
  const [port, setPort] = useState(String(settings.port));
  const [copied, setCopied] = useState(false);

  return (
    <div className="assistant-settings">
      <section>
        <h3>Model</h3>
        <label className="assistant-radio">
          <input
            type="radio"
            name="assistant-mode"
            checked={settings.mode === "agent"}
            onChange={() => void assistant.change({ mode: "agent" })}
          />
          An agent (Hermes Agent's API server), which uses FlowGo's tool server
        </label>
        <label className="assistant-radio">
          <input
            type="radio"
            name="assistant-mode"
            checked={settings.mode === "direct"}
            onChange={() => void assistant.change({ mode: "direct" })}
          />
          A model server (Ollama, LM Studio, llama.cpp, vLLM); FlowGo runs its tool calls
        </label>
        <label>
          Address
          <input value={url} onChange={(e) => setUrl(e.target.value)} onBlur={() => void assistant.change({ chat_url: url })} />
        </label>
        <label>
          Model name
          <input value={model} onChange={(e) => setModel(e.target.value)} onBlur={() => void assistant.change({ model })} />
        </label>
        <label>
          API key
          <input
            type="password"
            value={key}
            placeholder="Hermes: API_SERVER_KEY"
            onChange={(e) => setKey(e.target.value)}
            onBlur={() => void assistant.change({ api_key: key })}
          />
        </label>
      </section>
      <section>
        <h3>Tool server</h3>
        <label className="assistant-radio">
          <input
            type="checkbox"
            checked={settings.server_enabled}
            onChange={(e) => void assistant.change({ server_enabled: e.target.checked })}
          />
          Let agents on this computer work in FlowGo ({view.tools} tools)
        </label>
        <label>
          Port
          <input
            inputMode="numeric"
            value={port}
            onChange={(e) => setPort(e.target.value)}
            onBlur={() => void assistant.change({ port: Number(port) })}
          />
        </label>
        <p className={server.problem ? "assistant-status problem" : "assistant-status"}>
          {server.problem ?? (server.listening ? `Listening at ${view.mcp_url}` : "Off")}
        </p>
        <p className="assistant-hint">Add this to Hermes Agent's ~/.hermes/config.yaml, then run /reload-mcp in Hermes:</p>
        <pre className="assistant-config">{view.hermes_config}</pre>
        <div className="assistant-actions">
          <button
            type="button"
            className="button quiet"
            onClick={() => {
              void navigator.clipboard?.writeText(view.hermes_config).then(() => setCopied(true));
            }}
          >
            {copied ? "Copied" : "Copy"}
          </button>
          <button type="button" className="button quiet" onClick={() => void assistant.change({ new_token: true })}>
            New token
          </button>
        </div>
      </section>
    </div>
  );
}
