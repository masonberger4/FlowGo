// The cell cycle window: which population it fits, its settings, and the
// engine's fit (`platforms.cellcycle`, crates/flowgo-app/src/cellcycle.rs).
// A store of its own, made from the main store. Nothing is saved: the fit is
// asked for again when a setting changes.

import { isMarker } from "./markers";
import { useSyncExternalStore } from "react";
import { errorMessage, type ScaleRow } from "../engine/types";

import type { Store } from "./store";

export type CellCycleModel = "watson" | "dean_jett_fox";

export interface CellCyclePeak {
  mean: number;
  sd: number;
  cv: number;
  count: number;
  percent: number;
}

/** What `platforms.cellcycle` answers. */
export interface CellCycleResult {
  parameter_name: string;
  model: CellCycleModel;
  events: number;
  on_scale: number;
  g1: CellCyclePeak;
  s_count: number;
  s_percent: number;
  g2: CellCyclePeak;
  g2_g1_ratio: number;
  rmsd: number;
  fit_range: [number, number];
  min: number;
  max: number;
  counts: number[];
  curve_g1: number[];
  curve_s: number[];
  curve_g2: number[];
}

export interface CellCycleSettings {
  parameter: number | null;
  model: CellCycleModel;
  equalCv: boolean;
  /** The G2 mean fixed at this multiple of G1, or null to fit it. */
  ratio: number | null;
  /** The high end of the histogram, or null for the parameter's range. */
  max: number | null;
  bins: number;
}

export interface CellCycleState extends CellCycleSettings {
  open: boolean;
  sample: number | null;
  sampleName: string;
  population: number | null;
  populationName: string;
  parameters: ScaleRow[];
  result: CellCycleResult | null;
  /** The arguments `result` answers, for the math behind its numbers. */
  analysis: Record<string, unknown>;
  loading: boolean;
  problem: string | null;
}

const START: CellCycleState = {
  open: false,
  sample: null,
  sampleName: "",
  population: null,
  populationName: "",
  parameters: [],
  parameter: null,
  model: "watson",
  equalCv: false,
  ratio: null,
  max: null,
  bins: 512,
  result: null,
  analysis: {},
  loading: false,
  problem: null,
};

export interface ShowCellCycle {
  sample: number;
  sampleName: string;
  population: number | null;
  populationName: string;
}

const DNA = /\b(dapi|pi|propidium|dna|hoechst|7-?aad|draq|fxcycle|vybrant|sytox|dyecycle)/i;

/**
 * The parameter a cell cycle is most likely wanted on: the first whose name
 * or label names a DNA dye, an area one first; else the first parameter that
 * measures a stain; else the first.
 */
export function pickDnaParameter(rows: ScaleRow[]): number | null {
  const named = (row: ScaleRow) => `${row.name} ${row.label ?? ""}`;
  const dna = rows.filter((row) => DNA.test(named(row)));
  const area = dna.find((row) => /-A\b/.test(row.name));
  const pick = area ?? dna[0] ?? rows.find((row) => isMarker(row.name)) ?? rows[0];
  return pick?.index ?? null;
}

/** The arguments of `platforms.cellcycle` for a state. */
export function cellCycleArguments(state: CellCycleState): Record<string, unknown> | null {
  if (state.sample === null || state.parameter === null) return null;
  return {
    sample: state.sample,
    population: state.population,
    parameter: state.parameter,
    model: state.model,
    bins: state.bins,
    equal_cv: state.equalCv,
    ...(state.ratio === null ? {} : { g2_g1_ratio: state.ratio }),
    ...(state.max === null ? {} : { max: state.max }),
  };
}

export class CellCycleStore {
  private state: CellCycleState = START;
  private listeners = new Set<() => void>();
  private asked = 0;

  constructor(readonly main: Store) {}

  get = (): CellCycleState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<CellCycleState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Opens the window on a population and fits it with the last settings. */
  show = async (what: ShowCellCycle): Promise<void> => {
    const keep: CellCycleSettings = {
      parameter: null,
      model: this.state.model,
      equalCv: this.state.equalCv,
      ratio: this.state.ratio,
      max: null,
      bins: this.state.bins,
    };
    this.set({ ...START, ...keep, ...what, open: true, loading: true });
    const asked = ++this.asked;
    try {
      const parameters = await this.main.host.call<ScaleRow[]>("scales.list", { sample: what.sample });
      if (asked !== this.asked) return;
      this.set({ parameters, parameter: pickDnaParameter(parameters) });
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
    this.set({ ...START });
  };

  change = (patch: Partial<CellCycleSettings>): Promise<void> => {
    this.set(patch);
    return this.load();
  };

  private async load(): Promise<void> {
    const args = cellCycleArguments(this.state);
    if (args === null) {
      this.set({ loading: false, problem: "This sample has no parameter to fit." });
      return;
    }
    const asked = ++this.asked;
    this.set({ loading: true, problem: null });
    try {
      const result = await this.main.host.call<CellCycleResult>("platforms.cellcycle", args);
      if (asked !== this.asked) return;
      this.set({ result, analysis: args, loading: false });
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ result: null, loading: false, problem: errorMessage(error) });
    }
  }
}

let current: CellCycleStore | null = null;

/** The window's store, made on first use from the main store. */
export function cellCycleStore(main: Store): CellCycleStore {
  if (current === null || current.main !== main) current = new CellCycleStore(main);
  return current;
}

export function useCellCycleState(store: CellCycleStore): CellCycleState {
  return useSyncExternalStore(store.subscribe, store.get);
}
