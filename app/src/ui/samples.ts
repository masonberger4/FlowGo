// Sorting, filtering and windowing of the sample list. Kept apart from the
// component so it can be tested without a browser.

import type { SampleRow } from "../engine/types";
import type { Share } from "../state/shares";

export type SortKey = "added" | "name" | "well" | "events" | "percent" | "count";

export interface Sort {
  key: SortKey;
  descending: boolean;
}

const natural = new Intl.Collator("en", { numeric: true, sensitivity: "base" });

/** A well as numbers, so that A2 sorts before A10 and A12 before B1. */
export function wellOrder(well: string | null): [number, number] | null {
  const match = well === null ? null : /^\s*([A-Za-z]{1,2})\s*0*(\d{1,3})\s*$/.exec(well);
  if (!match) return null;
  const letters = (match[1] as string).toUpperCase();
  let row = 0;
  for (const letter of letters) row = row * 26 + (letter.charCodeAt(0) - 64);
  return [row, Number(match[2])];
}

function compareWell(a: SampleRow, b: SampleRow): number {
  const wa = wellOrder(a.well);
  const wb = wellOrder(b.well);
  // Samples without a well go last, in the order they were added.
  if (wa === null || wb === null) return wa === wb ? 0 : wa === null ? 1 : -1;
  return wa[0] - wb[0] || wa[1] - wb[1];
}

/** `shares` holds what the percent and count columns show. Samples without a value go last, in both directions. */
export function sortSamples(
  samples: readonly SampleRow[],
  sort: Sort,
  shares: ReadonlyMap<number, Share> = new Map(),
): SampleRow[] {
  const { key } = sort;
  if (key === "percent" || key === "count") {
    const value = (sample: SampleRow) => shares.get(sample.id)?.[key] ?? null;
    return [...samples].sort((a, b) => {
      const va = value(a);
      const vb = value(b);
      if (va === null || vb === null) return va === vb ? a.id - b.id : va === null ? 1 : -1;
      return (sort.descending ? vb - va : va - vb) || a.id - b.id;
    });
  }
  const compare: (a: SampleRow, b: SampleRow) => number =
    sort.key === "name"
      ? (a, b) => natural.compare(a.name, b.name)
      : sort.key === "well"
        ? compareWell
        : sort.key === "events"
          ? (a, b) => a.events - b.events
          : (a, b) => a.id - b.id;
  // Ties keep the order the samples were added in, in both directions.
  const direction = sort.descending ? -1 : 1;
  return [...samples].sort((a, b) => direction * compare(a, b) || a.id - b.id);
}

/** In the order to look in, or the other way round. */
export function sortByRank(
  samples: readonly SampleRow[],
  rank: ReadonlyMap<number, number>,
  descending: boolean,
): SampleRow[] {
  const at = (sample: SampleRow) => rank.get(sample.id) ?? rank.size;
  return [...samples].sort((a, b) => (descending ? at(b) - at(a) : at(a) - at(b)) || a.id - b.id);
}

/** What a sample holds, on one line: "HeLa · 10 · PE". Empty without a plate map. */
export function labelLine(sample: Pick<SampleRow, "labels">): string {
  return Object.values(sample.labels ?? {}).join(" · ");
}

/** The same with the names, a line for each: "Cell line: HeLa". */
export function labelLines(sample: Pick<SampleRow, "labels">): string[] {
  return Object.entries(sample.labels ?? {}).map(([name, value]) => `${name}: ${value}`);
}

export function filterSamples(samples: readonly SampleRow[], text: string): readonly SampleRow[] {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return samples;
  return samples.filter((sample) => {
    const haystack = `${sample.name} ${sample.well ?? ""} ${sample.plate ?? ""} ${labelLine(sample)}`.toLowerCase();
    return words.every((word) => haystack.includes(word));
  });
}

/** The rows of a long list that need to exist for what is on screen. */
export function visibleRange(
  scrollTop: number,
  viewportHeight: number,
  rowHeight: number,
  count: number,
  overscan = 8,
): { first: number; last: number } {
  const first = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
  const last = Math.min(count, Math.ceil((scrollTop + viewportHeight) / rowHeight) + overscan);
  return { first, last: Math.max(first, last) };
}
