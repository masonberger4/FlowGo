// The kinetics window: a statistic of one parameter of a population against
// time, with FlowJo's statistics of each marked time range
// (`platforms.kinetics`, crates/flowgo-app/src/kinetics.rs).

import type { ScaleRow } from "../engine/types";
import { PlatformStore, pickParameter, type PlatformState } from "./platformStore";
import type { Store } from "./store";

export type KineticsStatistic = "median" | "mean" | "geometric_mean" | "percentile" | "percent_over_threshold";
export type KineticsSmoothing = "none" | "moving_average" | "gaussian";

export interface KineticsRange {
  start_t: number;
  end_t: number;
  peak_t: number;
  peak: number;
  mean_y: number;
  slope: number;
  auc: number;
  dt: number;
}

/** What `platforms.kinetics` answers. */
export interface KineticsResult {
  parameter_name: string;
  time_name: string | null;
  events: number;
  span: [number, number];
  threshold: number | null;
  counts: number[];
  raw: (number | null)[];
  values: (number | null)[];
  ranges: (KineticsRange | null)[];
}

export interface KineticsSettings {
  parameter: number | null;
  statistic: KineticsStatistic;
  percentile: number;
  /** The threshold as a percentile of the baseline's events, used by "% over threshold" and "only cells over threshold". */
  thresholdPercentile: number;
  overThresholdOnly: boolean;
  smoothing: KineticsSmoothing;
  halfWidth: number;
  bins: number;
  /** Time ranges, in seconds, to summarise. The first is the baseline. */
  ranges: [number, number][];
}

export type KineticsState = PlatformState<KineticsSettings, KineticsResult>;

const KINETIC = /\b(indo|fluo|fura|calbryte|cal-?520|calcium|ca2?\+?|rhod)/i;

/** The parameter a kinetics curve is most likely wanted on: a calcium dye, else the first fluorescence parameter. */
export function pickKineticsParameter(rows: ScaleRow[]): number | null {
  return pickParameter(rows, KINETIC);
}

/** Whether the settings use a threshold. */
export function usesThreshold(s: KineticsSettings): boolean {
  return s.statistic === "percent_over_threshold" || s.overThresholdOnly;
}

/** The arguments of `platforms.kinetics` for a state. */
export function kineticsArguments(state: KineticsState): Record<string, unknown> | null {
  const s = state.settings;
  if (s.parameter === null) return null;
  // With no baseline range marked yet there is no threshold: the median is
  // drawn so that the baseline can be marked on it.
  const waiting = usesThreshold(s) && s.ranges.length === 0;
  const threshold = usesThreshold(s) && !waiting;
  return {
    sample: state.sample,
    population: state.population,
    parameter: s.parameter,
    statistic: waiting ? "median" : s.statistic,
    bins: s.bins,
    smoothing: s.smoothing,
    half_width: s.halfWidth,
    over_threshold_only: threshold && s.overThresholdOnly,
    ranges: s.ranges,
    ...(!waiting && s.statistic === "percentile" ? { percentile: s.percentile } : {}),
    ...(threshold ? { threshold_percentile: s.thresholdPercentile, threshold_range: s.ranges[0] } : {}),
  };
}

export type KineticsStore = PlatformStore<KineticsSettings, KineticsResult>;

let current: KineticsStore | null = null;

/** The window's store, made on first use from the main store. */
export function kineticsStore(main: Store): KineticsStore {
  if (current === null || current.main !== main) {
    current = new PlatformStore<KineticsSettings, KineticsResult>(main, {
      command: "platforms.kinetics",
      start: {
        parameter: null,
        statistic: "median",
        percentile: 50,
        thresholdPercentile: 95,
        overThresholdOnly: false,
        smoothing: "none",
        halfWidth: 2,
        bins: 256,
        ranges: [],
      },
      // Ranges are times in one sample's run: they start empty.
      carry: (last, parameters) => ({ ...last, parameter: pickKineticsParameter(parameters), ranges: [] }),
      args: kineticsArguments,
    });
  }
  return current;
}
