// What to show when there are several plots: the gates on the way to a
// population, and the wells of a plate. No events and no drawing here, so
// it is covered by unit tests.

import type { PopulationRow, SampleRow } from "../engine/types";
import { childrenOf, lineage } from "../state/tree";
import { gateAxes, onAxes } from "./axes";

/** One plot on the way to a population. */
export interface GateStep {
  /** The population the step's gate makes, or null for the plot of what comes after the last one. */
  row: PopulationRow | null;
  /** The population whose events the plot shows. */
  from: number | null;
  /** Null for a population that no gate drawn on a plot makes, such as a boolean one. */
  axes: { x: number; y: number | null } | null;
  /** The populations whose gates are drawn. */
  gates: number[];
}

/**
 * A plot for each gate from all events down to population `id`, then the
 * gates drawn inside it, when it has any. With no population only the first
 * gates are left.
 */
export function gateSteps(populations: readonly PopulationRow[], id: number | null): GateStep[] {
  const steps: GateStep[] = lineage(populations, id).map((row) => ({
    row,
    from: row.parent,
    axes: gateAxes(row.gate),
    gates: [row.id],
  }));
  const inside = childrenOf(populations, id);
  const next = inside.map((row) => gateAxes(row.gate)).find((axes) => axes !== null);
  if (next !== undefined && next !== null) {
    const gates = inside.filter((row) => {
      const axes = gateAxes(row.gate);
      return axes !== null && onAxes(axes, next);
    });
    steps.push({ row: null, from: id, axes: next, gates: gates.map((row) => row.id) });
  }
  return steps;
}

/** A well name as a row and a column, both from 0: "B07" and "B7" are 1 and 6. The engine's rule, `plate.rs`. */
export function wellPosition(well: string | null): { row: number; column: number } | null {
  const found = /^([A-P])(\d{1,2})$/i.exec(well?.trim() ?? "");
  const column = Number(found?.[2]);
  if (found === null || column < 1 || column > 24) return null;
  return { row: (found[1] as string).toUpperCase().charCodeAt(0) - 65, column: column - 1 };
}

/** The well a sample is in: the one its file names, or the one its name starts with, as in "A01-Sample_001.fcs". */
export function wellOf(sample: Pick<SampleRow, "name" | "well">): string | null {
  if (wellPosition(sample.well) !== null) return sample.well;
  const start = /^[A-Za-z0-9]*/.exec(sample.name)?.[0] ?? "";
  return wellPosition(start) === null ? null : start;
}

/** What a small plot has around it: its border, and the gap to the next one. */
const AROUND = 2;
const GAP = 2;
/** A plot smaller than this shows nothing. */
const SMALLEST = 20;

/**
 * The side of the square plots that show `rows` by `columns` of them in a
 * space, all at once unless they would be too small to read.
 */
export function fitSize(space: { width: number; height: number }, rows: number, columns: number): number {
  const side = (length: number, count: number) => (length - GAP * (count - 1)) / count - AROUND;
  return Math.max(SMALLEST, Math.floor(Math.min(side(space.width, columns), side(space.height, rows))));
}

/** The number of columns that makes `count` plots, one after the other, the largest in a space. */
export function fitColumns(space: { width: number; height: number }, count: number): number {
  let best = 1;
  for (let columns = 2; columns <= count; columns++) {
    if (fitSize(space, Math.ceil(count / columns), columns) > fitSize(space, Math.ceil(count / best), best)) best = columns;
  }
  return best;
}

export interface WellGrid {
  /** The first row and column used, from 0. */
  row: number;
  column: number;
  rows: number;
  columns: number;
  placed: { sample: SampleRow; row: number; column: number }[];
}

/**
 * The samples where their wells are on the plate, cut to the rows and
 * columns in use. Null when a sample names no well or two name the same
 * one: those are shown one after the other.
 */
export function wellGrid(samples: readonly SampleRow[]): WellGrid | null {
  const placed: WellGrid["placed"] = [];
  const taken = new Set<string>();
  for (const sample of samples) {
    const at = wellPosition(wellOf(sample));
    if (at === null || taken.has(`${at.row}|${at.column}`)) return null;
    taken.add(`${at.row}|${at.column}`);
    placed.push({ sample, ...at });
  }
  if (placed.length === 0) return null;
  const rows = placed.map((entry) => entry.row);
  const columns = placed.map((entry) => entry.column);
  const row = Math.min(...rows);
  const column = Math.min(...columns);
  return { row, column, rows: Math.max(...rows) - row + 1, columns: Math.max(...columns) - column + 1, placed };
}
