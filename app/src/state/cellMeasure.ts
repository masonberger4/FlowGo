// Measuring cells from their images: what the engine found out about the
// images (`images.check`), the settings, the run in progress and the runs a
// sample has (`images.measure`, crates/flowgo-app/src/image_measure.rs).
// A run is stored, stopped and removed like a t-SNE run (`embed.*`).

import { useSyncExternalStore } from "react";
import { errorMessage, type WorkspaceState } from "../engine/types";
import type { EmbedRow, EmbedStatus } from "./embed";
import type { Store } from "./store";

export type Measure =
  | "size"
  | "eccentricity"
  | "radial_moment"
  | "long_axis"
  | "short_axis"
  | "total"
  | "max"
  | "diffusivity"
  | "center_x"
  | "center_y"
  | "correlation"
  | "center_distance";

/** What can be measured, by the names of the A8 user's guide. */
export const MEASURES: { id: Measure; title: string; about: string; usual: boolean }[] = [
  { id: "size", title: "Size", about: "The number of pixels inside the outline.", usual: true },
  { id: "eccentricity", title: "Eccentricity", about: "0 for a round cell, toward 1 for a long one. Doublets are high.", usual: true },
  { id: "radial_moment", title: "Radial Moment", about: "How far the light is from its center, on average. Doublets are high.", usual: true },
  { id: "long_axis", title: "Long Axis Moment", about: "How far the light spreads along its longest axis.", usual: false },
  { id: "short_axis", title: "Short Axis Moment", about: "How far the light spreads along its shortest axis.", usual: false },
  { id: "total", title: "Total Intensity", about: "All the light inside the outline, above the background.", usual: true },
  { id: "max", title: "Max Intensity", about: "The brightest pixel of the image, above the background.", usual: true },
  { id: "diffusivity", title: "Diffusivity", about: "Total Intensity over Max Intensity. Light in spots is low, spread out light is high.", usual: true },
  { id: "center_x", title: "Center of Mass X", about: "The pixel column of the light's center.", usual: false },
  { id: "center_y", title: "Center of Mass Y", about: "The pixel row of the light's center.", usual: false },
  { id: "correlation", title: "Correlation", about: "How alike two fluorescence channels are, pixel by pixel, from -1 to 1.", usual: true },
  { id: "center_distance", title: "Delta Center of Mass", about: "How far apart the light of two fluorescence channels is.", usual: true },
];

/** What `images.check` answers. */
export interface ImageCheck {
  channels: string[];
  outline: string;
  threshold: number | null;
  first: number;
  numbering: "asked" | "found" | "matched" | "assumed";
  parameter: string | null;
  compared: number;
  agreement: [number, number] | null;
  warning: string | null;
}

/** The images to measure: those the gallery shows. */
export interface MeasureTarget {
  sample: number;
  population: number | null;
  folder: string;
  first: 0 | 1 | null;
}

export interface CellMeasureState {
  open: boolean;
  target: MeasureTarget | null;
  check: ImageCheck | null;
  checking: boolean;
  /** The channel outlines are taken from, or null for the engine's choice. */
  outline: string | null;
  /** The threshold typed in, or null for the automatic one. */
  threshold: number | null;
  /** Channels that are left out. */
  without: string[];
  measures: Measure[];
  /** Every cell with an image, or only those of the population shown. */
  scope: "population" | "all";
  runs: EmbedRow[];
  running: boolean;
  status: EmbedStatus | null;
  done: string | null;
  problem: string | null;
}

export const START: CellMeasureState = {
  open: false,
  target: null,
  check: null,
  checking: false,
  outline: null,
  threshold: null,
  without: [],
  measures: MEASURES.filter((m) => m.usual).map((m) => m.id),
  scope: "all",
  runs: [],
  running: false,
  status: null,
  done: null,
  problem: null,
};

/** Rounds to three digits, for a threshold on the screen. */
export const threeDigits = (value: number): string => String(Number(value.toPrecision(3)));

/** How it is known which event an image belongs to, in one or two sentences. */
export function numberingNote(check: ImageCheck): string {
  const { agreement, parameter, first } = check;
  const compared = `${check.compared.toLocaleString("en-US")} images`;
  if (check.numbering === "assumed") {
    const why =
      parameter === null
        ? "The file has no parameter to compare the images with."
        : agreement === null
          ? `Only ${compared} could be compared with ${parameter}.`
          : `On ${compared}, their brightness does not clearly follow ${parameter} either way.`;
    return `FlowGo cannot tell which event each image belongs to. ${why} Check a few cells against their plot, then choose above whether image numbers start at 0 or 1.`;
  }
  if (agreement === null || parameter === null) return `Image numbers start at ${first}. This could not be checked against the file.`;
  const [right, other] = first === 0 ? [agreement[0], agreement[1]] : [agreement[1], agreement[0]];
  return `Image numbers start at ${first}. On ${compared}, brightness and the file's ${parameter} have a correlation of ${right.toFixed(2)} when numbers start at ${first}, and ${other.toFixed(2)} when they start at ${1 - first}.`;
}

/** The arguments of `images.measure`, or null when there is nothing to run. */
export function measureArguments(state: CellMeasureState): Record<string, unknown> | null {
  const { target, check } = state;
  if (target === null || check === null || check.numbering === "assumed") return null;
  if ((state.threshold ?? check.threshold) === null) return null;
  const channels = check.channels.filter((name) => !state.without.includes(name));
  if (channels.length === 0 || state.measures.length === 0) return null;
  return {
    sample: target.sample,
    ...(state.scope === "all" ? {} : { population: target.population }),
    folder: target.folder,
    first: check.first,
    outline: check.outline,
    ...(state.threshold === null ? {} : { threshold: state.threshold }),
    channels,
    measures: state.measures,
  };
}

const POLL_MS = 400;

export class CellMeasureStore {
  private state: CellMeasureState = START;
  private listeners = new Set<() => void>();
  private asked = 0;
  private timer: ReturnType<typeof setInterval> | null = null;

  constructor(readonly main: Store) {}

  get = (): CellMeasureState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<CellMeasureState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  toggle = (): void => {
    this.set({ open: !this.state.open });
  };

  /** Follows the gallery to other images, and looks at them while the panel is open. */
  aim = (target: MeasureTarget | null): void => {
    const before = this.state.target;
    const same = before?.sample === target?.sample && before?.folder === target?.folder;
    this.set({
      target,
      ...(same ? {} : { check: null, outline: null, threshold: null, without: [], runs: [], done: null, problem: null }),
    });
    void this.look();
  };

  setOutline = (outline: string): void => {
    this.set({ outline, threshold: null, done: null });
    void this.look();
  };

  change = (patch: Partial<Pick<CellMeasureState, "threshold" | "without" | "measures" | "scope">>): void => {
    this.set({ ...patch, done: null });
  };

  /** Reads the sample's runs and what the images say. */
  private look = async (): Promise<void> => {
    const { target, outline } = this.state;
    const asked = ++this.asked;
    if (target === null) return;
    this.set({ checking: true, problem: null });
    try {
      const [check, runs] = await Promise.all([
        this.main.host.call<ImageCheck>("images.check", {
          sample: target.sample,
          folder: target.folder,
          ...(target.first === null ? {} : { first: target.first }),
          ...(outline === null ? {} : { outline }),
        }),
        this.runsOf(target.sample),
      ]);
      if (asked === this.asked) this.set({ check, runs, checking: false });
    } catch (error) {
      if (asked === this.asked) this.set({ check: null, checking: false, problem: errorMessage(error) });
    }
  };

  private async runsOf(sample: number): Promise<EmbedRow[]> {
    const runs = await this.main.host.call<EmbedRow[]>("embed.list", { sample });
    return runs.filter((run) => run.spec.method === "images");
  }

  private stopPolling(): void {
    if (this.timer !== null) clearInterval(this.timer);
    this.timer = null;
  }

  /** Measures; the measurements are added to the sample as parameters. */
  run = async (): Promise<void> => {
    const args = measureArguments(this.state);
    const sample = this.state.target?.sample;
    if (args === null || sample === undefined || this.state.running) return;
    this.set({ running: true, done: null, problem: null, status: null });
    this.stopPolling();
    this.timer = setInterval(() => {
      void this.main.host
        .call<EmbedStatus>("embed.status")
        .then((status) => {
          if (this.state.running) this.set({ status });
        })
        .catch(() => undefined);
    }, POLL_MS);
    try {
      const reply = await this.main.host.call<{ record: Omit<EmbedRow, "id">; report: { state: WorkspaceState } }>("images.measure", args);
      await this.main.adopt(reply.report.state);
      const count = reply.record.outputs.length;
      const done = `${reply.record.summary}. ${count} ${count === 1 ? "parameter" : "parameters"} added, with names that start with "Image". Pick them on any plot axis.`;
      this.main.toast("info", done);
      if (this.state.target?.sample === sample) this.set({ done, runs: await this.runsOf(sample) });
    } catch (error) {
      this.set({ problem: errorMessage(error) });
    } finally {
      this.stopPolling();
      this.set({ running: false, status: null });
    }
  };

  /** Asks the run in progress to stop. */
  cancel = async (): Promise<void> => {
    await this.main.host.call<EmbedStatus>("embed.cancel").catch(() => undefined);
  };

  /** Removes a run and its parameters, as a step of undo. */
  remove = async (id: number): Promise<void> => {
    const sample = this.state.target?.sample;
    await this.main.command<{ state: WorkspaceState }>("embed.remove", { id });
    if (sample !== undefined) {
      const runs = await this.runsOf(sample).catch(() => this.state.runs);
      if (this.state.target?.sample === sample) this.set({ runs, done: null });
    }
  };
}

let current: CellMeasureStore | null = null;

/** The panel's store, made on first use from the main store. */
export function cellMeasureStore(main: Store): CellMeasureStore {
  if (current === null || current.main !== main) current = new CellMeasureStore(main);
  return current;
}

export function useCellMeasureState(store: CellMeasureStore): CellMeasureState {
  return useSyncExternalStore(store.subscribe, store.get);
}
