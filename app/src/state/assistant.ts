// The Assistant: an AI agent that works FlowGo through the engine's own
// commands. This store keeps the panel's conversation, the agent's steps
// and its settings. The engine side is crates/flowgo-app/src/assistant.

import { useSyncExternalStore } from "react";
import { errorMessage } from "../engine/types";

import type { Store } from "./store";

export type ChatMode = "agent" | "direct";

export interface AssistantSettings {
  server_enabled: boolean;
  port: number;
  token: string;
  chat_url: string;
  api_key: string;
  model: string;
  mode: ChatMode;
  timeout_secs: number;
}

export interface ServerStatus {
  listening: number | null;
  problem: string | null;
}

export interface AssistantView {
  settings: AssistantSettings;
  server: ServerStatus;
  mcp_url: string;
  hermes_config: string;
  claude_code_command: string;
  claude_desktop_config: string;
  tools: number;
  /** The skills that come with FlowGo: written procedures for whole jobs. */
  skills: { name: string; title: string; description: string }[];
}

export interface Activity {
  seq: number;
  at: number;
  source: "mcp" | "panel";
  tool: string;
  arguments: unknown;
  error: boolean;
  held: boolean;
  summary: string;
}

export type ChatItem =
  | { kind: "user"; text: string }
  | { kind: "assistant"; text: string }
  | { kind: "step"; step: Activity }
  | { kind: "problem"; text: string };

export interface AssistantState {
  open: boolean;
  showSettings: boolean;
  view: AssistantView | null;
  items: ChatItem[];
  waiting: boolean;
}

/** How often the panel asks for the agent's steps, in milliseconds. */
const POLL_MS = 1000;

export class AssistantStore {
  private state: AssistantState = { open: false, showSettings: false, view: null, items: [], waiting: false };
  private listeners = new Set<() => void>();
  private lastSeq = 0;
  private timer: ReturnType<typeof setInterval> | null = null;
  private polling = false;

  constructor(readonly main: Store) {}

  get = (): AssistantState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<AssistantState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Loads the settings and starts following the agent when its server is on. */
  start = async (): Promise<void> => {
    try {
      const view = await this.main.host.call<AssistantView>("assistant.get");
      // Steps from before this window opened are not shown.
      const now = await this.main.host.call<{ entries: Activity[] }>("assistant.activity", { after: 0 });
      this.lastSeq = now.entries.at(-1)?.seq ?? 0;
      this.set({ view });
      this.schedule();
    } catch {
      // An engine without the assistant leaves the button inert.
    }
  };

  stop = (): void => {
    if (this.timer !== null) clearInterval(this.timer);
    this.timer = null;
  };

  /** Follows the agent while the server is on, the panel is open or a reply is awaited. */
  private schedule(): void {
    const wanted = this.state.open || this.state.waiting || (this.state.view?.settings.server_enabled ?? false);
    if (wanted && this.timer === null) this.timer = setInterval(() => void this.poll(), POLL_MS);
    if (!wanted) this.stop();
  }

  private async poll(): Promise<void> {
    if (this.polling) return;
    this.polling = true;
    try {
      const reply = await this.main.host.call<{ entries: Activity[]; server: ServerStatus }>("assistant.activity", {
        after: this.lastSeq,
      });
      const view = this.state.view;
      if (view && JSON.stringify(view.server) !== JSON.stringify(reply.server)) {
        // The server started, stopped or moved: show its address as it is now.
        this.set({ view: await this.main.host.call<AssistantView>("assistant.get") });
      }
      if (reply.entries.length > 0) {
        this.lastSeq = reply.entries.at(-1)?.seq ?? this.lastSeq;
        const steps: ChatItem[] = reply.entries.map((step) => ({ kind: "step", step }));
        this.set({ items: [...this.state.items, ...steps] });
        await this.main.sync();
      }
    } catch {
      // The next tick tries again.
    } finally {
      this.polling = false;
    }
  }

  toggle = (): void => {
    this.set({ open: !this.state.open });
    this.schedule();
  };

  close = (): void => {
    this.set({ open: false });
    this.schedule();
  };

  toggleSettings = (): void => this.set({ showSettings: !this.state.showSettings });

  clear = (): void => this.set({ items: [] });

  /** Sends the person's message with the conversation so far. */
  send = async (text: string): Promise<void> => {
    const message = text.trim();
    if (message === "" || this.state.waiting) return;
    this.set({ items: [...this.state.items, { kind: "user", text: message }], waiting: true });
    this.schedule();
    const messages = this.state.items.flatMap((item) =>
      item.kind === "user"
        ? [{ role: "user", content: item.text }]
        : item.kind === "assistant"
          ? [{ role: "assistant", content: item.text }]
          : [],
    );
    try {
      const reply = await this.main.host.call<{ content: string }>("assistant.chat", { messages });
      await this.poll();
      this.set({ items: [...this.state.items, { kind: "assistant", text: reply.content || "(no answer)" }] });
    } catch (error) {
      await this.poll();
      this.set({ items: [...this.state.items, { kind: "problem", text: errorMessage(error) }] });
    } finally {
      this.set({ waiting: false });
      this.schedule();
      await this.main.sync().catch(() => {});
    }
  };

  /** Writes FlowGo's skills as SKILL.md files into a folder the person picks. */
  saveSkills = async (): Promise<void> => {
    try {
      const folder = await this.main.host.pickFolder({ title: "Save FlowGo's skill files in this folder" });
      if (folder === null) return;
      const saved = await this.main.host.call<{ folder: string; skills: number }>("assistant.skills_save", { folder });
      this.main.toast("info", `Saved ${saved.skills} skills in ${saved.folder}.`);
    } catch (error) {
      this.main.toast("error", errorMessage(error));
    }
  };

  /** Changes settings; the engine answers with them all. */
  change = async (patch: Partial<AssistantSettings> & { new_token?: boolean }): Promise<void> => {
    try {
      const view = await this.main.host.call<AssistantView>("assistant.set", patch);
      this.set({ view });
      this.schedule();
    } catch (error) {
      this.main.toast("error", errorMessage(error));
    }
  };
}

let current: AssistantStore | null = null;

export function assistantStore(main: Store): AssistantStore {
  if (current === null || current.main !== main) current = new AssistantStore(main);
  return current;
}

export function useAssistantState(store: AssistantStore): AssistantState {
  return useSyncExternalStore(store.subscribe, store.get);
}
