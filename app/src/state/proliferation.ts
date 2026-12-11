// The proliferation window: FlowJo's dye dilution model fitted to a
// population (`platforms.proliferation`, crates/flowgo-app/src/proliferation.rs).

import type { ScaleRow } from "../engine/types";
import { PlatformStore, pickParameter, type PlatformState } from "./platformStore";
import type { Store } from "./store";

export interface ProliferationGeneration {
  index: number;
  mean: number;
  count: number;
  percent: number;
}

/** What `platforms.proliferation` answers. */
export interface ProliferationResult {
  parameter_name: string;
  events: number;
  on_scale: number;
  generations: ProliferationGeneration[];
  ratio: number;
  cv: number;
  division_index: number;
  proliferation_index: number | null;
  percent_divided: number;
  expansion_index: number;
  replication_index: number | null;
  rmsd: number;
  log_min: number;
  log_max: number;
  counts: number[];
  curves: number[][];
}

export interface ProliferationSettings {
  parameter: number | null;
  /** Generation 0 fixed at this fluorescence, or null to fit it. */
  generation0: number | null;
  /** The peak ratio fixed, or null to fit it. */
  ratio: number | null;
  /** The CV fixed, in percent, or null to fit it. */
  cv: number | null;
  /** Generations to model, or null for as many as fit. */
  peaks: number | null;
  bins: number;
}

export type ProliferationState = PlatformState<ProliferationSettings, ProliferationResult>;

const DYE = /\b(cfse|cfda|celltrace|cell ?trace|ctv|ctfr|ctyellow|efluor ?670|cpd|pkh|cytotell|dilution|prolif)/i;

/** The parameter a proliferation dye is most likely on. */
export function pickDyeParameter(rows: ScaleRow[]): number | null {
  return pickParameter(rows, DYE);
}

/** The arguments of `platforms.proliferation` for a state. */
export function proliferationArguments(state: ProliferationState): Record<string, unknown> | null {
  const s = state.settings;
  if (s.parameter === null) return null;
  return {
    sample: state.sample,
    population: state.population,
    parameter: s.parameter,
    bins: s.bins,
    ...(s.generation0 === null ? {} : { generation0: s.generation0 }),
    ...(s.ratio === null ? {} : { ratio: s.ratio }),
    ...(s.cv === null ? {} : { cv: s.cv }),
    ...(s.peaks === null ? {} : { peaks: s.peaks }),
  };
}

export type ProliferationStore = PlatformStore<ProliferationSettings, ProliferationResult>;

let current: ProliferationStore | null = null;

/** The window's store, made on first use from the main store. */
export function proliferationStore(main: Store): ProliferationStore {
  if (current === null || current.main !== main) {
    current = new PlatformStore<ProliferationSettings, ProliferationResult>(main, {
      command: "platforms.proliferation",
      start: { parameter: null, generation0: null, ratio: null, cv: null, peaks: null, bins: 256 },
      // Generation 0 belongs to one dye on one sample's scale: it starts free.
      carry: (last, parameters) => ({ ...last, parameter: pickDyeParameter(parameters), generation0: null }),
      args: proliferationArguments,
    });
  }
  return current;
}
