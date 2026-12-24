// Named versions of the workspace: the dialog's open flag and the list. A
// store of its own, made from the main store, like the keywords dialog's.

import { useSyncExternalStore } from "react";
import type { WorkspaceState } from "../engine/types";
import type { Store } from "./store";

/** One row of `versions.list` (crates/flowgo-app/src/versions.rs), newest first. */
export interface VersionRow {
  id: number;
  name: string;
  at_unix_ms: number;
  /** FlowGo saved it by itself before going back to another. */
  automatic: boolean;
  /** Nothing was edited since it was saved or gone back to. */
  current: boolean;
}

interface WentBack {
  done: boolean;
  kept: VersionRow | null;
  state: WorkspaceState;
}

export interface VersionsState {
  open: boolean;
  rows: VersionRow[];
  /** The list has been read since the dialog was opened. */
  loaded: boolean;
}

export class VersionsStore {
  private state: VersionsState = { open: false, rows: [], loaded: false };
  private listeners = new Set<() => void>();
  /** Counts what was asked for, so a late answer does not replace a newer list. */
  private asked = 0;

  constructor(private readonly main: Store) {}

  get = (): VersionsState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<VersionsState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Opens the dialog. It reads the list itself, and again when the workspace changes. */
  show = (): void => this.set({ open: true, rows: [], loaded: false });

  hide = (): void => this.set({ open: false });

  load = (): Promise<void> =>
    this.fill(() => this.main.host.call<VersionRow[]>("versions.list"));

  private async fill(ask: () => Promise<VersionRow[]>): Promise<void> {
    const asked = ++this.asked;
    const rows = await ask();
    if (asked === this.asked) this.set({ rows, loaded: true });
  }

  /** Saves the workspace as it is now. Resolves to true when it is saved. */
  async save(name: string): Promise<boolean> {
    let saved = false;
    await this.main.perform("Saving the version", async () => {
      await this.main.stored();
      await this.fill(() => this.main.host.call<VersionRow[]>("versions.save", { name }));
      saved = true;
    });
    return saved;
  }

  remove = (id: number): Promise<void> =>
    this.main.perform(null, () => this.fill(() => this.main.host.call<VersionRow[]>("versions.remove", { id })));

  /** Goes back to a version and says where the work until now is kept. */
  goBack = (version: VersionRow): Promise<void> =>
    this.main.perform("Going back to the version", async () => {
      const report = await this.main.move<WentBack>("versions.restore", { id: version.id });
      if (!report.done) {
        this.main.toast("info", `The workspace is already the same as “${version.name}”.`);
        return;
      }
      this.hide();
      this.main.toast(
        "info",
        `Went back to “${version.name}”. Undo takes you forward again.`,
        report.kept === null ? undefined : [`Your work until now is kept as the version “${report.kept.name}”.`],
      );
    });
}

const stores = new WeakMap<Store, VersionsStore>();

export function versionsStore(main: Store): VersionsStore {
  let store = stores.get(main);
  if (store === undefined) {
    store = new VersionsStore(main);
    stores.set(main, store);
  }
  return store;
}

export function useVersionsState(store: VersionsStore): VersionsState {
  return useSyncExternalStore(store.subscribe, store.get);
}
