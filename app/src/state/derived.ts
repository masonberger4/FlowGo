// Derived parameters: the dialog's open flag and the engine's list. A store
// of its own, made from the main store, like the cell image gallery's.

import { useSyncExternalStore } from "react";
import type { WorkspaceState } from "../engine/types";
import type { Store } from "./store";

/** One row of `derived.list` (crates/flowgo-app/src/derived.rs). */
export interface DerivedRow {
  id: number;
  name: string;
  formula: string;
  min: number;
  max: number;
  /** How many samples have every parameter the formula uses. */
  samples: number;
}

/** What `derived.check` answers. */
export interface FormulaCheck {
  parameters: string[];
  reads_as: string;
}

export interface DerivedState {
  open: boolean;
  rows: DerivedRow[];
  loading: boolean;
}

/** A step of undo, as `derived.put` and `derived.remove` answer it. */
interface StepReply {
  done: boolean;
  label: string | null;
  state: WorkspaceState;
}

export interface DerivedEdit {
  id: number | null;
  name: string;
  formula: string;
  min: number;
  max: number;
}

export class DerivedStore {
  private state: DerivedState = { open: false, rows: [], loading: false };
  private listeners = new Set<() => void>();

  constructor(private readonly main: Store) {}

  get = (): DerivedState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<DerivedState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  show = (): void => {
    this.set({ open: true });
    void this.load();
  };

  hide = (): void => this.set({ open: false });

  /** Reads the list again: after an edit, an undo or a redo. */
  async load(): Promise<void> {
    this.set({ loading: true });
    try {
      this.set({ rows: await this.main.host.call<DerivedRow[]>("derived.list") });
    } catch {
      this.set({ rows: [] });
    } finally {
      this.set({ loading: false });
    }
  }

  /** Reads a formula without saving it, against the sample in focus. */
  check(formula: string): Promise<FormulaCheck> {
    const { focus } = this.main.get();
    return this.main.host.call<FormulaCheck>("derived.check", { formula, sample: focus ?? undefined });
  }

  /** Creates or changes a derived parameter. Resolves to true when it is saved. */
  async save(edit: DerivedEdit): Promise<boolean> {
    const report = await this.main.command<StepReply>("derived.put", {
      id: edit.id ?? undefined,
      name: edit.name,
      formula: edit.formula,
      min: edit.min,
      max: edit.max,
    });
    await this.load();
    return report !== null;
  }

  async remove(id: number): Promise<void> {
    await this.main.command<StepReply>("derived.remove", { id });
    await this.load();
  }
}

const stores = new WeakMap<Store, DerivedStore>();

export function derivedStore(main: Store): DerivedStore {
  let store = stores.get(main);
  if (store === undefined) {
    store = new DerivedStore(main);
    stores.set(main, store);
  }
  return store;
}

export function useDerivedState(store: DerivedStore): DerivedState {
  return useSyncExternalStore(store.subscribe, store.get);
}
