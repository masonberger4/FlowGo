// How a table's samples are put together into conditions: one row for each
// combination of what the wells hold, and the control each is compared with
// (crates/flowgo-app/src/conditions.rs). Kept apart from the editor so it
// can be tested without a browser.

import type { SampleRow } from "../engine/types";
import type { ColumnRecord, TablePreview } from "./tables";

export interface Compare {
  /** The plate-map column, one of `by`, that tells a control from the rest. */
  column: string;
  control: string;
  /** Values with a control of their own, or null for none. */
  controls?: Record<string, string | null>;
  /** What a control has in common with its row; without it, every other column of `by`. */
  within?: string[];
  as?: "ratio" | "difference";
  /** Counts and percentages are compared too. */
  counts?: boolean;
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

/** Whether a column says how many cells there are, as a number or a share: those are compared only when asked. */
export function countsCells(column: ColumnRecord): boolean {
  return column.kind === "statistic" && (column.stat === "count" || column.stat.startsWith("freq_"));
}

/** What the rows are and what they are compared with, in one line. */
export function conditionsLine(conditions: Conditions): string {
  const { by, compare } = conditions;
  const list = (names: readonly string[]) => (names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`);
  const rows = `One row per ${list(by)}`;
  if (compare === undefined) return `${rows}.`;
  const within = withinOf(conditions);
  const same = within.length > 0 ? ` with the same ${list(within)}` : "";
  const own = Object.keys(compare.controls ?? {}).length;
  const others = own === 0 ? "" : `, ${own} with a control of ${own === 1 ? "its" : "their"} own or none`;
  return `${rows}. ${compare.as === "difference" ? "Difference from" : "Ratio to"} ${compare.control}${same}${others}.`;
}

/** The columns of one statistic of the table, side by side under its name. */
export interface Block {
  /** The name shown, and the whole one with the population's path. */
  label: string;
  full: string;
  parts: { name: string; at: number }[];
}

/** How a table by condition is laid out on screen. Numbers are the preview's columns. */
export interface Arranged {
  /** What the wells hold, and the control unless it is the same in every row. */
  held: number[];
  /** The number of wells, said once for every statistic that has the same. */
  wells: number | null;
  blocks: Block[];
  /** SDs that no condition has, which are left out. */
  withoutSd: number;
}

/**
 * Lays a preview out so that it takes little width: one heading for the
 * columns of a statistic, the number of wells once, and no column for an SD
 * that no condition has or for a control that every row shares, which
 * conditionsLine names. Exports keep every column.
 */
export function arrange(preview: Pick<TablePreview, "headers" | "rows">, places: readonly Place[], columns: readonly ColumnRecord[]): Arranged {
  const { headers, rows } = preview;
  const held: number[] = [];
  const counts: number[] = [];
  const shared = (at: number) => rows.length > 0 && rows[0]?.cells[at] !== "" && rows.every((row) => row.cells[at] === rows[0]?.cells[at]);
  places.forEach(({ part }, at) => {
    if (part === "control" && shared(at)) return;
    if (part === "condition" || part === "control" || part === "keyword") held.push(at);
    if (part === "n") counts.push(at);
  });
  const same = (a: number, b: number) => rows.every((row) => row.cells[a] === row.cells[b]);
  const most = rows.map((row) => Math.max(...counts.map((at) => Number(row.cells[at]))));
  const wells = counts.find((at) => rows.every((row, i) => Number(row.cells[at]) === most[i])) ?? null;

  const blocks = new Map<number, Block>();
  let withoutSd = 0;
  places.forEach(({ part, column }, at) => {
    if (column === null || part === "keyword") return;
    const header = headers[at] ?? "";
    const cut = header.lastIndexOf(" | ");
    const full = cut < 0 ? header : header.slice(0, cut);
    const block = blocks.get(column) ?? { label: shortLabel(full, columns[column]), full, parts: [] };
    blocks.set(column, block);
    if (part === "sd" && rows.length > 0 && rows.every((row) => row.cells[at] === "")) {
      withoutSd += 1;
      return;
    }
    if (part === "n" && wells !== null && same(at, wells)) return;
    block.parts.push({ name: header.slice(cut < 0 ? 0 : cut + 3), at });
  });
  const list = [...blocks.values()];
  // Two populations of the same name need their paths to be told apart.
  for (const block of list.filter((one) => list.some((other) => other !== one && other.label === one.label))) block.label = block.full;
  return { held, wells, blocks: list, withoutSd };
}

/** A statistic's header without the populations above its own. */
function shortLabel(full: string, column: ColumnRecord | undefined): string {
  if (column?.kind !== "statistic" || column.rename) return full;
  const above = column.path.slice(0, -1).map((name) => `${name}/`).join("");
  return full.startsWith(above) ? full.slice(above.length) : full;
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
