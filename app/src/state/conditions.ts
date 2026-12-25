// How a table's samples are put together into conditions: one row for each
// combination of what the wells hold, and the control each is compared with
// (crates/flowgo-app/src/conditions.rs). Kept apart from the editor so it
// can be tested without a browser.

import type { SampleRow } from "../engine/types";

export interface Compare {
  /** The plate-map column, one of `by`, that tells a control from the rest. */
  column: string;
  control: string;
  /** Values with a control of their own, or null for none. */
  controls?: Record<string, string | null>;
  /** What a control has in common with its row; without it, every other column of `by`. */
  within?: string[];
  as?: "ratio" | "difference";
}

export interface Conditions {
  by: string[];
  compare?: Compare;
}

/** What one column of a table by condition holds, and the table's column it is made from. */
export interface Place {
  part: "condition" | "control" | "keyword" | "mean" | "sd" | "n" | "compare";
  column: number | null;
}

/** A plate-map column and its values in these samples. */
export interface HeldColumn {
  name: string;
  values: string[];
  /** How many of the samples have a value. */
  samples: number;
}

const natural = new Intl.Collator("en", { numeric: true, sensitivity: "base" });

/** The plate-map columns these samples have values for, by name. */
export function heldColumns(samples: readonly Pick<SampleRow, "labels">[]): HeldColumn[] {
  const columns = new Map<string, HeldColumn>();
  for (const sample of samples) {
    for (const [name, text] of Object.entries(sample.labels ?? {})) {
      const value = text.trim();
      if (value === "") continue;
      const key = name.toLowerCase();
      const column = columns.get(key) ?? { name, values: [], samples: 0 };
      columns.set(key, column);
      column.samples += 1;
      if (!column.values.includes(value)) column.values.push(value);
    }
  }
  for (const column of columns.values()) column.values.sort(natural.compare);
  return [...columns.values()].sort((a, b) => natural.compare(a.name, b.name));
}

/** The conditions to begin with: every column that several samples share a value of. */
export function startConditions(columns: readonly HeldColumn[]): Conditions {
  const shared = columns.filter((column) => column.values.length < column.samples);
  return { by: (shared.length > 0 ? shared : columns).map((column) => column.name) };
}

/** The conditions with a column added at the end, or taken away with what was compared by it. */
export function toggleBy(conditions: Conditions, name: string): Conditions {
  const { by, compare } = conditions;
  if (!by.includes(name)) return { ...conditions, by: [...by, name] };
  const next: Conditions = { by: by.filter((other) => other !== name) };
  if (compare !== undefined && compare.column !== name) {
    next.compare = compare.within === undefined ? compare : { ...compare, within: compare.within.filter((other) => other !== name) };
  }
  return next;
}

/** The columns a control has in common with its row. */
export function withinOf({ by, compare }: Conditions): string[] {
  return compare === undefined ? [] : (compare.within ?? by.filter((name) => name !== compare.column));
}

/** The conditions with one of those columns ticked or not. */
export function toggleWithin(conditions: Conditions, name: string): Conditions {
  const { by, compare } = conditions;
  if (compare === undefined) return conditions;
  const now = withinOf(conditions);
  const wanted = by.filter((other) => other !== compare.column && now.includes(other) !== (other === name));
  const { within: _within, ...rest } = compare;
  const all = wanted.length === by.length - 1;
  return { by, compare: all ? rest : { ...rest, within: wanted } };
}

/** The conditions with a control for one value: another one, none (null), or the usual (undefined). */
export function controlFor(conditions: Conditions, value: string, control: string | null | undefined): Conditions {
  const { by, compare } = conditions;
  if (compare === undefined) return conditions;
  const { [value]: _old, ...controls } = compare.controls ?? {};
  if (control !== undefined) controls[value] = control;
  return { by, compare: { ...compare, controls } };
}

/** The most values that get a curve colour of their own, as in crates/flowgo-app/src/overlays.rs. */
const MOST_CURVES = 12;

/**
 * The columns to begin overlays by condition with: curves for the stains, or
 * else for the column with the most values that colors can tell apart, and
 * plots for the next one that several samples share a value of.
 */
export function startOverlays(columns: readonly HeldColumn[]): { curves: string; plots: string } {
  const shared = columns.filter((column) => column.values.length > 1 && column.values.length < column.samples);
  const most = [...shared].sort((a, b) => b.values.length - a.values.length);
  const fits = most.filter((column) => column.values.length <= MOST_CURVES);
  const curves = (fits.find((column) => /stain|antibod/i.test(column.name)) ?? fits[0] ?? most[0] ?? columns[0])?.name ?? "";
  return { curves, plots: most.find((column) => column.name !== curves)?.name ?? "" };
}
