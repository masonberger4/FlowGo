// Updates of FlowGo itself: whether a newer version is published, its
// download, and starting its installer. A store of its own, made from the
// main store, like the keyword dialog's.

import { useSyncExternalStore } from "react";
import { errorMessage } from "../engine/types";
import type { Update } from "../host";
import type { Store } from "./store";

export interface UpdatesState {
  /** The dialog is open. */
  open: boolean;
  step: "idle" | "checking" | "current" | "found" | "downloading" | "downloaded" | "installing";
  /** The newer version, once found. */
  update: Update | null;
  /** Bytes downloaded so far. */
  received: number;
  /** What went wrong last. */
  error: string | null;
}

export class UpdatesStore {
  private state: UpdatesState = { open: false, step: "idle", update: null, received: 0, error: null };
  private listeners = new Set<() => void>();
  private started = false;

  constructor(private readonly main: Store) {}

  get = (): UpdatesState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<UpdatesState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** The check when FlowGo starts. Without a connection it says nothing. */
  start = (): void => {
    if (this.started) return;
    this.started = true;
    void this.check(true);
  };

  /** Opens the dialog, which looks for an update unless one is already known. */
  show = (): void => {
    this.set({ open: true });
    if (this.state.update === null) void this.check(false);
  };

  hide = (): void => this.set({ open: false });

  private async check(quiet: boolean): Promise<void> {
    if (this.state.step === "checking") return;
    this.set({ step: "checking", error: null });
    try {
      const update = await this.main.host.checkForUpdate();
      this.set({ step: update === null ? "current" : "found", update });
    } catch (error) {
      // The dialog may have been opened while the quiet check was running.
      this.set({ step: "idle", error: quiet && !this.state.open ? null : errorMessage(error) });
    }
  }

  retry = (): void => void this.check(false);

  download = async (): Promise<void> => {
    if (this.state.step !== "found") return;
    this.set({ step: "downloading", received: 0, error: null });
    try {
      await this.main.host.downloadUpdate((received) => this.set({ received }));
      this.set({ step: "downloaded" });
    } catch (error) {
      this.set({ step: "found", error: errorMessage(error) });
    }
  };

  /** Installs the downloaded update, which closes FlowGo and starts the new version. */
  install = async (): Promise<void> => {
    if (this.state.step !== "downloaded") return;
    // The question about saving for FlowJo comes first, as on closing.
    this.set({ open: false });
    await this.main.leave(async () => {
      this.set({ step: "installing", error: null });
      try {
        await this.main.host.installUpdate();
      } catch (error) {
        this.set({ open: true, step: "downloaded", error: errorMessage(error) });
      }
    });
  };
}

const stores = new WeakMap<Store, UpdatesStore>();

export function updatesStore(main: Store): UpdatesStore {
  let store = stores.get(main);
  if (store === undefined) {
    store = new UpdatesStore(main);
    stores.set(main, store);
  }
  return store;
}

export function useUpdatesState(store: UpdatesStore): UpdatesState {
  return useSyncExternalStore(store.subscribe, store.get);
}
