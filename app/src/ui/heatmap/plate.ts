// What the plate heat map asks the engine for and how it lays the answer
// out: which samples make a plate, the grid of wells, the colour of a
// value. No events and no drawing here, so all of it is covered by unit
// tests.

import type { PopulationRow, SampleRow, StatName } from "../../engine/types";
import { formatStat } from "../statistics";

/** One sample on the plate, as `plate.heatmap` answers. */
export interface HeatCell {
  sample: number;
  name: string;
  well?: string;
  /** From 0 at row A. */
  row?: number;
  /** From 0 at column 1. */
  column?: number;
  value: number | null;
  /** Why there is no value. */
  problem?: string;
}

export interface HeatReply {
  cells: HeatCell[];
  low: number | null;
  high: number | null;
}

/** A statistic the heat map can colour wells by. */
export interface HeatStat {
  stat: StatName;
  label: string;
  /** True for a statistic of a parameter. */
  parameter: boolean;
  /** True for a statistic that is a percentage. */
  percent: boolean;
}

export const HEAT_STATS: readonly HeatStat[] = [
  { stat: "count", label: "Count", parameter: false, percent: false },
  { stat: "freq_parent", label: "Freq. of parent", parameter: false, percent: true },
  { stat: "freq_grandparent", label: "Freq. of grandparent", parameter: false, percent: true },
  { stat: "freq_total", label: "Freq. of total", parameter: false, percent: true },
  { stat: "median", label: "Median", parameter: true, percent: false },
  { stat: "mean", label: "Mean", parameter: true, percent: false },
  { stat: "geometric_mean", label: "Geometric mean", parameter: true, percent: false },
  { stat: "sd", label: "SD", parameter: true, percent: false },
  { stat: "cv", label: "CV", parameter: true, percent: true },
  { stat: "robust_sd", label: "Robust SD", parameter: true, percent: false },
  { stat: "robust_cv", label: "Robust CV", parameter: true, percent: true },
];

export function heatStat(stat: string): HeatStat {
  return HEAT_STATS.find((row) => row.stat === stat) ?? (HEAT_STATS[0] as HeatStat);
}

/** A set of samples the heat map can show: all, one plate, or one group. */
export interface PlateSource {
  /** `all`, `plate:<name>` or `group:<id>`. */
  key: string;
  label: string;
  samples: number[];
}

/**
 * The sets of samples on offer: every sample, each plate when the files
 * name more than one, and each group. Files that name no plate, such as
 * the ZE5's, are told apart by a group.
 */
export function plateSources(
  samples: readonly SampleRow[],
  groups: readonly { id: number; name: string; members: readonly number[] }[],
): PlateSource[] {
  const sources: PlateSource[] = [{ key: "all", label: "All samples", samples: samples.map((sample) => sample.id) }];
  const plates = new Map<string, number[]>();
  for (const sample of samples) {
    if (sample.plate === null || sample.plate === "") continue;
    const ids = plates.get(sample.plate);
    if (ids) ids.push(sample.id);
    else plates.set(sample.plate, [sample.id]);
  }
  if (plates.size > 1) {
    for (const [plate, ids] of plates) sources.push({ key: `plate:${plate}`, label: `Plate ${plate}`, samples: ids });
  }
  for (const group of groups) {
    sources.push({ key: `group:${group.id}`, label: `Group ${group.name}`, samples: [...group.members] });
  }
  return sources;
}

/** A population to choose, by its names from the top of the tree. */
export interface PathChoice {
  path: string[];
  /** The path as one line: "Cells / Single Cells". */
  label: string;
}

/** Every population of a tree as a path of names, parents before children. */
export function populationPaths(populations: readonly PopulationRow[]): PathChoice[] {
  const paths = new Map<number, string[]>();
  const choices: PathChoice[] = [];
  for (const row of populations) {
    const above = row.parent === null || row.parent === undefined ? [] : paths.get(row.parent);
    if (!above) continue;
    const path = [...above, row.name];
    paths.set(row.id, path);
    choices.push({ path, label: path.join(" / ") });
  }
  // Children follow their parent, as the gating tree lists them.
  return choices.sort((a, b) => {
    const shared = Math.min(a.path.length, b.path.length);
    for (let i = 0; i < shared; i++) {
      const order = (a.path[i] as string).localeCompare(b.path[i] as string);
      if (order !== 0) return order;
    }
    return a.path.length - b.path.length;
  });
}

/** One well of the grid. */
export interface Well {
  /** "A1". */
  label: string;
  /** The sample shown, when the well holds one. */
  cell: HeatCell | null;
  /** Further samples that name the same well and are not shown. */
  hidden: HeatCell[];
}

export interface PlateGrid {
  rows: number;
  columns: number;
  /** By row, then column. */
  wells: Well[][];
  /** Samples whose file names no well. */
  unplaced: HeatCell[];
  /** Wells that more than one sample names. */
  doubled: number;
}

export const rowLetter = (row: number): string => String.fromCharCode(65 + row);

/**
 * The cells on a plate: 8 by 12 wells, or 16 by 24 when any sample sits
 * outside that. The first sample to name a well is shown in it.
 */
export function plateGrid(cells: readonly HeatCell[]): PlateGrid {
  const placed = cells.filter((cell) => cell.row !== undefined && cell.column !== undefined);
  const large = placed.some((cell) => (cell.row as number) >= 8 || (cell.column as number) >= 12);
  const rows = large ? 16 : 8;
  const columns = large ? 24 : 12;
  const wells: Well[][] = [];
  for (let row = 0; row < rows; row++) {
    const line: Well[] = [];
    for (let column = 0; column < columns; column++) line.push({ label: `${rowLetter(row)}${column + 1}`, cell: null, hidden: [] });
    wells.push(line);
  }
  let doubled = 0;
  for (const cell of placed) {
    const well = wells[cell.row as number]?.[cell.column as number];
    if (!well) continue;
    if (well.cell === null) {
      well.cell = cell;
    } else {
      if (well.hidden.length === 0) doubled++;
      well.hidden.push(cell);
    }
  }
  return { rows, columns, wells, unplaced: cells.filter((cell) => !placed.includes(cell)), doubled };
}

/**
 * Where a value falls between the plate's smallest and largest, from 0 to
 * 1. A plate whose wells all hold the same value sits in the middle.
 */
export function heatPosition(value: number, low: number, high: number): number {
  if (!(high > low)) return 0.5;
  return Math.min(1, Math.max(0, (value - low) / (high - low)));
}

/** The ramp's colour at a position, and whether dark text reads on it. */
export function heatColour(ramp: Uint8ClampedArray, position: number): { fill: string; darkText: boolean } {
  const index = Math.round(255 * Math.min(1, Math.max(0, position))) * 4;
  const [r, g, b] = [ramp[index] as number, ramp[index + 1] as number, ramp[index + 2] as number];
  // Perceived brightness, 0 to 255.
  const brightness = 0.299 * r + 0.587 * g + 0.114 * b;
  return { fill: `rgb(${r}, ${g}, ${b})`, darkText: brightness > 140 };
}

/** A value as a well shows it: a percentage keeps one decimal. */
export function formatHeat(value: number | null | undefined, percent: boolean): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "–";
  return percent ? `${value.toFixed(1)}%` : formatStat(value);
}

/** A value short enough for a small well: "12.3k", "4.6M". */
export function formatShort(value: number | null | undefined, percent: boolean): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "";
  if (percent) return value.toFixed(Math.abs(value) >= 99.95 ? 0 : 1);
  const size = Math.abs(value);
  const scaled = (divisor: number, unit: string): string => {
    const part = value / divisor;
    return `${Math.abs(part) >= 99.5 ? part.toFixed(0) : part.toFixed(1)}${unit}`;
  };
  if (size >= 999.5e6) return scaled(1e9, "G");
  if (size >= 999.5e3) return scaled(1e6, "M");
  if (size >= 9999.5) return scaled(1e3, "k");
  if (size >= 99.95) return value.toFixed(0);
  if (size >= 9.995) return value.toFixed(1);
  return String(Number(value.toPrecision(2)));
}

/**
 * The plate as text for a spreadsheet: a line of column numbers, then one
 * line per row, tabs between wells. A well without a value is empty.
 */
export function plateText(grid: PlateGrid): string {
  const head = ["", ...Array.from({ length: grid.columns }, (_, column) => String(column + 1))].join("\t");
  const lines = grid.wells.map((line, row) =>
    [rowLetter(row), ...line.map((well) => (well.cell?.value === null || well.cell?.value === undefined ? "" : String(well.cell.value)))].join("\t"),
  );
  return [head, ...lines].join("\n");
}
