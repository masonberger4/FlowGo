// The t-SNE, UMAP and FlowSOM window: which population it runs on, the
// parameters and settings, the run in progress, and the runs a sample has
// (`embed.*`, crates/flowgo-app/src/embed.rs). A store of its own, made from
// the main store. A run adds parameters to the sample, so the main store
// follows the workspace state it reports.

import { useSyncExternalStore } from "react";
import { errorMessage, type ScaleRow, type WorkspaceState } from "../engine/types";

import type { Store } from "./store";

export type EmbedMethod = "tsne" | "umap" | "flowsom";

export const METHOD_TITLES: Record<EmbedMethod, string> = {
  tsne: "t-SNE",
  umap: "UMAP",
  flowsom: "FlowSOM",
};

export interface EmbedSettings {
  method: EmbedMethod;
  /** The most events mapped; more are downsampled. Null: the engine's default. */
  events: number | null;
  seed: number;
  iterations: number;
  perplexity: number;
  optSne: boolean;
  neighbors: number;
  minDist: number;
  xdim: number;
  ydim: number;
  metaclusters: number;
}

export interface EmbedOutput {
  name: string;
  min: number;
  max: number;
}

/** A stored run, as `embed.list` lists it. */
export interface EmbedRow {
  id: number;
  sample: number;
  spec: { method: EmbedMethod; population: number | null; inputs: string[]; events: number | null; seed: number };
  outputs: EmbedOutput[];
  used: number;
  summary: string;
}

export interface EmbedStatus {
  running: boolean;
  method: string;
  phase: string;
  step: number;
  of: number;
}

interface RunReply {
  id: number;
  record: Omit<EmbedRow, "id">;
  report: { state: WorkspaceState };
}

export interface EmbedState extends EmbedSettings {
  open: boolean;
  sample: number | null;
  sampleName: string;
  population: number | null;
  populationName: string;
  parameters: ScaleRow[];
  /** The positions of the parameters chosen to run on. */
  chosen: number[];
  runs: EmbedRow[];
  running: boolean;
  status: EmbedStatus | null;
  done: string | null;
  problem: string | null;
}

export const DEFAULTS: EmbedSettings = {
  method: "tsne",
  events: null,
  seed: 1,
  iterations: 1000,
  perplexity: 30,
  optSne: true,
  neighbors: 15,
  minDist: 0.5,
  xdim: 10,
  ydim: 10,
  metaclusters: 10,
};

const START: EmbedState = {
  ...DEFAULTS,
  open: false,
  sample: null,
  sampleName: "",
  population: null,
  populationName: "",
  parameters: [],
  chosen: [],
  runs: [],
  running: false,
  status: null,
  done: null,
  problem: null,
};

export interface ShowEmbed {
  sample: number;
  sampleName: string;
  population: number | null;
  populationName: string;
  method: EmbedMethod;
}

const SKIPPED = /^(fsc|ssc|time|width|height|event|lightloss|tsne_|umap_|flowsom_)/i;

/**
 * The parameters a run is most likely wanted on: every one that is not
 * scatter, time or the result of another run; when that leaves none, all.
 * A compensated parameter is taken in place of the detector it is named
 * after.
 */
export function pickInputs(rows: ScaleRow[]): number[] {
  const names = new Set(rows.map((row) => row.name));
  const picked = rows.filter(
    (row) => !SKIPPED.test(row.name) && !(names.has(`Comp-${row.name}`) && !row.name.startsWith("Comp-")),
  );
  return (picked.length > 0 ? picked : rows).map((row) => row.index);
}

/** The arguments of `embed.run` for a state. */
export function runArguments(state: EmbedState): Record<string, unknown> | null {
  if (state.sample === null || state.chosen.length === 0) return null;
  const common = {
    sample: state.sample,
    population: state.population,
    parameters: [...state.chosen].sort((a, b) => a - b),
    method: state.method,
    seed: state.seed,
    ...(state.events === null ? {} : { events: state.events }),
  };
  switch (state.method) {
    case "tsne":
      return { ...common, iterations: state.iterations, perplexity: state.perplexity, opt_sne: state.optSne };
    case "umap":
      return { ...common, neighbors: state.neighbors, min_dist: state.minDist };
    case "flowsom":
      return { ...common, xdim: state.xdim, ydim: state.ydim, metaclusters: state.metaclusters };
  }
}

/** How far a run is, as a share from 0 to 1, or null when unknown. */
export function progressShare(status: EmbedStatus | null): number | null {
  if (status === null || status.of <= 0) return null;
  return Math.min(1, Math.max(0, status.step / status.of));
}

const POLL_MS = 400;

export class EmbedStore {
  private state: EmbedState = START;
  private listeners = new Set<() => void>();
  private asked = 0;
  private timer: ReturnType<typeof setInterval> | null = null;

  constructor(readonly main: Store) {}

  get = (): EmbedState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<EmbedState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Opens the window on a population, keeping the last settings. */
  show = async (what: ShowEmbed): Promise<void> => {
    const keep: EmbedSettings = { ...DEFAULTS };
    for (const key of Object.keys(DEFAULTS) as (keyof EmbedSettings)[]) {
      (keep as unknown as Record<string, unknown>)[key] = this.state[key];
    }
    const running = this.state.running;
    this.set({ ...START, ...keep, ...what, open: true, running, status: this.state.status });
    await this.load();
    if (this.state.problem === null) this.set({ chosen: pickInputs(this.state.parameters) });
  };

  hide = (): void => {
    this.asked++;
    this.set({ open: false });
  };

  /** Forgets everything, for a workspace that was closed or changed for another. */
  reset = (): void => {
    this.asked++;
    this.stopPolling();
    this.set({ ...START });
  };

  change = (patch: Partial<EmbedSettings>): void => {
    this.set({ ...patch, done: null });
  };

  toggle = (index: number, on: boolean): void => {
    const chosen = this.state.chosen.filter((p) => p !== index);
    this.set({ chosen: on ? [...chosen, index] : chosen, done: null });
  };

  choose = (chosen: number[]): void => {
    this.set({ chosen, done: null });
  };

  /** The sample's parameters and runs, read again. */
  private async load(): Promise<void> {
    const sample = this.state.sample;
    if (sample === null) return;
    const asked = ++this.asked;
    try {
      const [parameters, runs] = await Promise.all([
        this.main.host.call<ScaleRow[]>("scales.list", { sample }),
        this.main.host.call<EmbedRow[]>("embed.list", { sample }),
      ]);
      if (asked !== this.asked) return;
      this.set({ parameters, runs, problem: null });
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ problem: errorMessage(error) });
    }
  }

  private startPolling(): void {
    this.stopPolling();
    this.timer = setInterval(() => {
      void this.main.host
        .call<EmbedStatus>("embed.status")
        .then((status) => {
          if (this.state.running) this.set({ status });
        })
        .catch(() => undefined);
    }, POLL_MS);
  }

  private stopPolling(): void {
    if (this.timer !== null) clearInterval(this.timer);
    this.timer = null;
  }

  /** Runs the tool; the new parameters are added to the sample. */
  run = async (): Promise<void> => {
    const args = runArguments(this.state);
    if (args === null || this.state.running) return;
    const title = METHOD_TITLES[this.state.method];
    this.set({ running: true, done: null, problem: null, status: null });
    this.startPolling();
    try {
      const reply = await this.main.host.call<RunReply>("embed.run", args);
      this.stopPolling();
      this.set({ running: false, status: null });
      await this.main.adopt(reply.report.state);
      const names = reply.record.outputs.map((output) => output.name).join(" and ");
      const done = `${title} on ${reply.record.used.toLocaleString("en-US")} events added ${names}. Pick them on any plot axis.`;
      this.set({ done });
      this.main.toast("info", done);
      if (this.state.open) await this.load();
    } catch (error) {
      this.stopPolling();
      this.set({ running: false, status: null, problem: errorMessage(error) });
    }
  };

  /** Asks the run in progress to stop. */
  cancel = async (): Promise<void> => {
    await this.main.host.call<EmbedStatus>("embed.cancel").catch(() => undefined);
  };

  /** Removes a run and its parameters, as a step of undo. */
  remove = async (id: number): Promise<void> => {
    await this.main.command<{ state: WorkspaceState }>("embed.remove", { id });
    await this.load();
  };
}

let current: EmbedStore | null = null;

/** The window's store, made on first use from the main store. */
export function embedStore(main: Store): EmbedStore {
  if (current === null || current.main !== main) current = new EmbedStore(main);
  return current;
}

export function useEmbedState(store: EmbedStore): EmbedState {
  return useSyncExternalStore(store.subscribe, store.get);
}
