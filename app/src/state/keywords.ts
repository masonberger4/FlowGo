// Keyword editing: the dialog's open flag and the keywords of the sample in
// focus. A store of its own, made from the main store, like the derived
// parameters dialog's.

import { useSyncExternalStore } from "react";
import type { WorkspaceState } from "../engine/types";
import type { Store } from "./store";

/** One row of `keywords.list` (crates/flowgo-app/src/keywords.rs). */
export interface KeywordEntry {
  name: string;
  /** The value FlowGo uses: the workspace's edit when there is one. */
  value: string;
  /** The FCS file's own value, when the file has the keyword. */
  file_value: string | null;
  edited: boolean;
  /** Says how the data is stored, so it cannot be edited. */
  locked: boolean;
  clipped: boolean;
}

interface SampleKeywords {
  sample: number;
  file_read: boolean;
  keywords: KeywordEntry[];
}

interface StepReply {
  done: boolean;
  label: string | null;
  state: WorkspaceState;
}

export interface KeywordsState {
  open: boolean;
  /** The sample the list is of. */
  sample: number | null;
  fileRead: boolean;
  rows: KeywordEntry[];
  loading: boolean;
}

export class KeywordsStore {
  private state: KeywordsState = { open: false, sample: null, fileRead: true, rows: [], loading: false };
  private listeners = new Set<() => void>();

  constructor(private readonly main: Store) {}

  get = (): KeywordsState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<KeywordsState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  show = (): void => {
    this.set({ open: true });
    void this.load();
  };

  hide = (): void => this.set({ open: false });

  /** Reads the keywords of the sample in focus again. */
  async load(): Promise<void> {
    const { focus } = this.main.get();
    if (focus === null) {
      this.set({ sample: null, rows: [] });
      return;
    }
    this.set({ loading: true, sample: focus });
    try {
      const reply = await this.main.host.call<SampleKeywords>("keywords.list", { sample: focus });
      this.set({ rows: reply.keywords, fileRead: reply.file_read });
    } catch {
      this.set({ rows: [] });
    } finally {
      this.set({ loading: false });
    }
  }

  /** Sets a keyword on samples. Resolves to true when it is saved. */
  async setKeyword(samples: number[], name: string, value: string): Promise<boolean> {
    const report = await this.main.command<StepReply>("keywords.set", { samples, name, value });
    await this.load();
    return report !== null;
  }

  async revert(samples: number[], name: string): Promise<void> {
    await this.main.command<StepReply>("keywords.revert", { samples, name });
    await this.load();
  }
}

const stores = new WeakMap<Store, KeywordsStore>();

export function keywordsStore(main: Store): KeywordsStore {
  let store = stores.get(main);
  if (store === undefined) {
    store = new KeywordsStore(main);
    stores.set(main, store);
  }
  return store;
}

export function useKeywordsState(store: KeywordsStore): KeywordsState {
  return useSyncExternalStore(store.subscribe, store.get);
}
