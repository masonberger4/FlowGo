// What the statistics panel asks the engine for and how it shows the
// answer. No events and no drawing here, so all of it is covered by unit
// tests.

import type { ScaleRow, StatName, StatSpec } from "../engine/types";

/** One statistic of a parameter, as the panel shows it. */
export interface ParameterStat {
  stat: StatName;
  /** The short name on the panel. */
  label: string;
  /** The full name, for the tooltip and for copying. */
  name: string;
  /** True for a statistic that is a percentage. */
  percent: boolean;
}

/** The statistics shown for each chosen parameter, in the order shown. */
export const PARAMETER_STATS: readonly ParameterStat[] = [
  { stat: "median", label: "Median", name: "Median", percent: false },
  { stat: "mean", label: "Mean", name: "Mean", percent: false },
  { stat: "geometric_mean", label: "Geo. mean", name: "Geometric mean", percent: false },
  { stat: "sd", label: "SD", name: "SD", percent: false },
  { stat: "cv", label: "CV", name: "CV", percent: true },
  { stat: "robust_sd", label: "rSD", name: "Robust SD", percent: false },
  { stat: "robust_cv", label: "rCV", name: "Robust CV", percent: true },
];

/** The statistics of the population itself, in the order asked. */
const POPULATION_STATS: readonly StatName[] = ["count", "freq_parent", "freq_grandparent", "freq_total"];

/**
 * The requests of one `stats.compute` call: the population's count and
 * frequencies, then every statistic of every chosen parameter. Null is all
 * events, which have no parent: the engine answers nothing for those.
 */
export function statRequests(population: number | null, parameters: readonly number[]): StatSpec[] {
  const of = population === null ? {} : { population };
  const requests: StatSpec[] = POPULATION_STATS.map((stat) => ({ ...of, stat }));
  for (const parameter of parameters) {
    for (const { stat } of PARAMETER_STATS) requests.push({ ...of, stat, parameter });
  }
  return requests;
}

/** The statistics of one population, laid out for the panel. */
export interface Statistics {
  count: number | null;
  /** Percent of the population it is gated from. */
  ofParent: number | null;
  /** Percent of the population its parent is gated from. */
  ofGrandparent: number | null;
  /** Percent of all events in the sample. */
  ofTotal: number | null;
  /** One row per chosen parameter: its position, then a value per entry of `PARAMETER_STATS`. */
  parameters: { parameter: number; values: (number | null)[] }[];
}

/** Lays out the values the engine sent for `statRequests(population, parameters)`. */
export function readStatistics(parameters: readonly number[], values: readonly (number | null | undefined)[]): Statistics {
  const at = (index: number) => values[index] ?? null;
  const first = POPULATION_STATS.length;
  return {
    count: at(0),
    ofParent: at(1),
    ofGrandparent: at(2),
    ofTotal: at(3),
    parameters: parameters.map((parameter, row) => ({
      parameter,
      values: PARAMETER_STATS.map((_, column) => at(first + row * PARAMETER_STATS.length + column)),
    })),
  };
}

const grouped = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });

/**
 * A statistic's value in four significant digits, with thousands grouped:
 * "12,346", "523.4", "52.35", "0.01235". Nothing shows as a dash.
 */
export function formatStat(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "–";
  if (value === 0) return "0";
  const size = Math.abs(value);
  if (size >= 1e9 || size < 1e-4) return value.toExponential(2).replace("e+", "e");
  if (size >= 999.95) return grouped.format(value);
  if (size >= 99.995) return value.toFixed(1);
  if (size >= 9.9995) return value.toFixed(2);
  if (size >= 0.99995) return value.toFixed(3);
  return String(Number(value.toPrecision(4)));
}

/** The name a parameter is listed by: its marker when it has one. */
export function parameterTitle(parameter: Pick<ScaleRow, "name" | "label">): string {
  const label = parameter.label?.trim();
  return label ? label : parameter.name;
}

/** The detector's name beside a marker, or nothing when the title already is that name. */
export function parameterDetail(parameter: Pick<ScaleRow, "name" | "label">): string {
  return parameterTitle(parameter) === parameter.name ? "" : parameter.name;
}

/**
 * The parameters of a sample that are chosen, in the sample's order. The
 * choice is kept by name, so it holds from sample to sample.
 */
export function chosenParameters<T extends Pick<ScaleRow, "name">>(parameters: readonly T[], chosen: readonly string[]): T[] {
  const names = new Set(chosen);
  return parameters.filter((parameter) => names.has(parameter.name));
}

/**
 * The choice after `name` is switched on or off. Names of parameters this
 * sample lacks are kept, for the samples that have them.
 */
export function toggleParameter(chosen: readonly string[], name: string): string[] {
  return chosen.includes(name) ? chosen.filter((other) => other !== name) : [...chosen, name];
}

const cell = (value: number | null) => (value === null ? "" : String(value));

/**
 * The statistics as tab-separated text, with every number in full, for
 * pasting into a spreadsheet.
 */
export function statisticsText(
  sample: string,
  population: string,
  statistics: Statistics,
  parameters: readonly Pick<ScaleRow, "index" | "name" | "label">[],
): string {
  const lines = [
    `Sample\t${sample}`,
    `Population\t${population}`,
    `Count\t${cell(statistics.count)}`,
    `Freq. of parent\t${cell(statistics.ofParent)}`,
    `Freq. of grandparent\t${cell(statistics.ofGrandparent)}`,
    `Freq. of total\t${cell(statistics.ofTotal)}`,
  ];
  if (statistics.parameters.length > 0) {
    lines.push("", ["Parameter", ...PARAMETER_STATS.map((stat) => stat.name)].join("\t"));
    for (const row of statistics.parameters) {
      const parameter = parameters.find((other) => other.index === row.parameter);
      const detail = parameter === undefined ? "" : parameterDetail(parameter);
      const title = parameter === undefined ? `Parameter ${row.parameter + 1}` : parameterTitle(parameter);
      lines.push([detail ? `${title} (${detail})` : title, ...row.values.map(cell)].join("\t"));
    }
  }
  return `${lines.join("\n")}\n`;
}
