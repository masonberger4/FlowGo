// What the gating tree panel shows, worked out from the engine's tree. No
// events and no drawing here, so all of it is covered by unit tests.

import type { PopulationKind, PopulationRow, SampleRow } from "../engine/types";
import { pathOf } from "../state/tree";

/** One line of the gating tree as it is listed. */
export interface TreeLine {
  population: PopulationRow;
  /** 1 for a population gated from all events. */
  depth: number;
  /** How many populations are gated directly from it. */
  children: number;
  /** Whether those are listed under it. */
  open: boolean;
  /** Its names from the top of the tree, joined: the key its open state is kept by. */
  key: string;
}

/** The key a population's open state is kept by, the same on every sample. */
export function pathKey(path: readonly string[]): string {
  return path.join("\u0000");
}

/**
 * The tree as a list from top to bottom: each population is followed by
 * what is gated from it, unless it is closed. Siblings keep the engine's
 * order, the order they were made in.
 */
export function treeLines(populations: readonly PopulationRow[], closed: ReadonlySet<string>): TreeLine[] {
  const byParent = new Map<number | null, PopulationRow[]>();
  for (const population of populations) {
    const siblings = byParent.get(population.parent);
    if (siblings === undefined) byParent.set(population.parent, [population]);
    else siblings.push(population);
  }
  const lines: TreeLine[] = [];
  // A tree that loops is refused by the engine; this keeps a broken one from hanging the panel.
  const listed = new Set<number>();
  const list = (parent: number | null, depth: number, above: readonly string[]) => {
    for (const population of byParent.get(parent) ?? []) {
      if (listed.has(population.id)) continue;
      listed.add(population.id);
      const path = [...above, population.name];
      const key = pathKey(path);
      const children = byParent.get(population.id)?.length ?? 0;
      const open = children > 0 && !closed.has(key);
      lines.push({ population, depth, children, open, key });
      if (open) list(population.id, depth + 1, path);
    }
  };
  list(null, 1, []);
  return lines;
}

/** Every population gated from `id`, at any depth. */
export function descendants(populations: readonly PopulationRow[], id: number): number[] {
  const found: number[] = [];
  const within = new Set([id]);
  // Parents come before their children in the engine's list, but a second
  // pass costs nothing and does not lean on that.
  for (let grew = true; grew; ) {
    grew = false;
    for (const population of populations) {
      if (population.parent !== null && within.has(population.parent) && !within.has(population.id)) {
        within.add(population.id);
        found.push(population.id);
        grew = true;
      }
    }
  }
  return found;
}

/** A population's names from the top of the tree, for showing: "Cells / Singlets". */
export function pathLabel(populations: readonly PopulationRow[], id: number | null): string {
  if (id === null) return "All events";
  const path = pathOf(populations, id);
  return path.length > 0 ? path.join(" / ") : "All events";
}

const whole = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });

/** A count of events: "1,234,567". */
export function formatCount(count: number | null | undefined): string {
  return count === null || count === undefined ? "–" : whole.format(count);
}

/**
 * A frequency in percent the way FlowJo's tables show one: three
 * significant digits and at most two decimals. A share too small for two
 * decimals is not shown as zero.
 */
export function formatPercent(percent: number | null | undefined): string {
  if (percent === null || percent === undefined || !Number.isFinite(percent)) return "–";
  if (percent === 0) return "0";
  const size = Math.abs(percent);
  if (size < 0.005) return percent > 0 ? "<0.01" : "0";
  if (size >= 99.95) return percent.toFixed(0);
  if (size >= 9.995) return percent.toFixed(1);
  return percent.toFixed(2);
}

/** What a population is made by, in words. */
export function kindLabel(kind: PopulationKind, inverted: boolean): string {
  const names: Record<PopulationKind, string> = {
    polygon: "Polygon gate",
    rectangle: "Rectangle gate",
    ellipse: "Ellipse gate",
    range: "Range gate",
    not: "Everything outside another population",
    and: "Events in all of several populations",
    or: "Events in any of several populations",
  };
  return inverted ? `${names[kind]}, inverted` : names[kind];
}

/** A set of samples a sample's gates can be applied to. */
export interface ApplyTarget {
  key: "all" | "selected" | "plate" | "panel";
  label: string;
  /** The samples, never with the one the gates come from. */
  ids: number[];
}

/**
 * The sets of samples the gates of `from` can be applied to: every other
 * sample, the ones selected in the list, the rest of its plate and the
 * samples with its panel. A set that is empty, or the same as "all", is
 * left out.
 */
export function applyTargets(
  samples: readonly SampleRow[],
  selected: ReadonlySet<number>,
  from: number | null,
): ApplyTarget[] {
  const source = samples.find((sample) => sample.id === from);
  if (source === undefined) return [];
  const others = samples.filter((sample) => sample.id !== source.id);
  if (others.length === 0) return [];
  const ids = (list: readonly SampleRow[]) => list.map((sample) => sample.id);
  const targets: ApplyTarget[] = [{ key: "all", label: "All other samples", ids: ids(others) }];

  const picked = others.filter((sample) => selected.has(sample.id));
  if (picked.length > 0 && picked.length < others.length) {
    targets.push({ key: "selected", label: "The selected samples", ids: ids(picked) });
  }
  if (source.plate !== null) {
    const plate = others.filter((sample) => sample.plate === source.plate);
    if (plate.length > 0 && plate.length < others.length) {
      targets.push({ key: "plate", label: `The rest of its plate (${source.plate})`, ids: ids(plate) });
    }
  }
  const panel = others.filter((sample) => sample.panel === source.panel);
  if (panel.length > 0 && panel.length < others.length) {
    targets.push({ key: "panel", label: "Samples with the same panel", ids: ids(panel) });
  }
  return targets;
}

/** "1 sample" or "3 samples". */
export function plural(count: number, one: string, many: string): string {
  return `${whole.format(count)} ${count === 1 ? one : many}`;
}
