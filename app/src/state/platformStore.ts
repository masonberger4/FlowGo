// A small store for a platform window (proliferation, kinetics): which
// population it analyses, its settings, and the engine's answer. Nothing is
// saved: the answer is asked for again when a setting changes. The cell cycle
// window (cellCycle.ts) is the pattern this follows.

import { isMarker } from "./markers";
import { useSyncExternalStore } from "react";
import { errorMessage, type ScaleRow } from "../engine/types";

import type { Store } from "./store";

export interface ShowPlatform {
  sample: number;
  sampleName: string;
  population: number | null;
  populationName: string;
}

export interface PlatformState<S, R> extends ShowPlatform {
  open: boolean;
  parameters: ScaleRow[];
  settings: S;
  result: R | null;
  /** The arguments `result` answers, for the math behind its numbers. */
  analysis: Record<string, unknown>;
  loading: boolean;
  problem: string | null;
}

export interface PlatformSpec<S, R> {
  command: string;
  /** Settings when the window is first opened. */
  start: S;
  /** The settings kept from the last population, given the new parameters. */
  carry: (last: S, parameters: ScaleRow[]) => S;
  /** The engine's arguments, or null when there is nothing to analyse. */
  args: (state: PlatformState<S, R>) => Record<string, unknown> | null;
}

export class PlatformStore<S, R> {
  private state: PlatformState<S, R>;
  private listeners = new Set<() => void>();
  private asked = 0;

  constructor(
    readonly main: Store,
    readonly spec: PlatformSpec<S, R>,
  ) {
    this.state = this.empty();
  }

  private empty(): PlatformState<S, R> {
    return {
      open: false,
      sample: 0,
      sampleName: "",
      population: null,
      populationName: "",
      parameters: [],
      settings: this.spec.start,
      result: null,
      analysis: {},
      loading: false,
      problem: null,
    };
  }

  get = (): PlatformState<S, R> => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<PlatformState<S, R>>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Opens the window on a population and analyses it with the last settings. */
  show = async (what: ShowPlatform): Promise<void> => {
    const last = this.state.settings;
    this.set({ ...this.empty(), ...what, settings: last, open: true, loading: true });
    const asked = ++this.asked;
    try {
      const parameters = await this.main.host.call<ScaleRow[]>("scales.list", { sample: what.sample });
      if (asked !== this.asked) return;
      this.set({ parameters, settings: this.spec.carry(last, parameters) });
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ loading: false, problem: errorMessage(error) });
      return;
    }
    await this.load();
  };

  hide = (): void => {
    this.asked++;
    this.set({ open: false, result: null, loading: false });
  };

  /** Forgets everything, for a workspace that was closed or changed for another. */
  reset = (): void => {
    this.asked++;
    this.state = this.empty();
    for (const listener of this.listeners) listener();
  };

  change = (patch: Partial<S>): Promise<void> => {
    this.set({ settings: { ...this.state.settings, ...patch } });
    return this.load();
  };

  private async load(): Promise<void> {
    const args = this.spec.args(this.state);
    if (args === null) {
      this.set({ loading: false, problem: "This sample has no parameter to analyse." });
      return;
    }
    const asked = ++this.asked;
    this.set({ loading: true, problem: null });
    try {
      const result = await this.main.host.call<R>(this.spec.command, args);
      if (asked !== this.asked) return;
      this.set({ result, analysis: args, loading: false });
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ result: null, loading: false, problem: errorMessage(error) });
    }
  }
}

export function usePlatformState<S, R>(store: PlatformStore<S, R>): PlatformState<S, R> {
  return useSyncExternalStore(store.subscribe, store.get);
}


/** The first parameter whose name or label matches, an area one first; else the first that measures a stain; else the first. */
export function pickParameter(rows: ScaleRow[], wanted: RegExp): number | null {
  const named = (row: ScaleRow) => `${row.name} ${row.label ?? ""}`;
  const hits = rows.filter((row) => wanted.test(named(row)));
  const area = hits.find((row) => /-A\b/.test(row.name));
  const pick = area ?? hits[0] ?? rows.find((row) => isMarker(row.name)) ?? rows[0];
  return pick?.index ?? null;
}

