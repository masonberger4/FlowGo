// Finding populations in a gating tree.

import type { PopulationRow } from "../engine/types";

/**
 * The names from the top of the tree down to a population. Empty when the
 * population is not in the tree.
 */
export function pathOf(populations: readonly PopulationRow[], id: number): string[] {
  const byId = new Map(populations.map((population) => [population.id, population]));
  const path: string[] = [];
  let next = byId.get(id);
  // The bound guards against a tree that loops, which the engine refuses.
  for (let steps = 0; next !== undefined && steps <= populations.length; steps++) {
    path.unshift(next.name);
    next = next.parent === null ? undefined : byId.get(next.parent);
  }
  return path;
}

/** The population at a path of names, or null when the tree has none there. */
export function findPath(populations: readonly PopulationRow[], path: readonly string[]): number | null {
  if (path.length === 0) return null;
  let parent: number | null = null;
  for (const name of path) {
    const found = populations.find((population) => population.parent === parent && population.name === name);
    if (found === undefined) return null;
    parent = found.id;
  }
  return parent;
}

/** The populations gated directly from `parent`, in the order they were made. */
export function childrenOf(populations: readonly PopulationRow[], parent: number | null): PopulationRow[] {
  return populations.filter((population) => population.parent === parent);
}

/** The populations from the top of the tree down to `id`. */
export function lineage(populations: readonly PopulationRow[], id: number | null): PopulationRow[] {
  const byId = new Map(populations.map((population) => [population.id, population]));
  const path: PopulationRow[] = [];
  let next = id === null ? undefined : byId.get(id);
  for (let steps = 0; next !== undefined && steps <= populations.length; steps++) {
    path.unshift(next);
    next = next.parent === null ? undefined : byId.get(next.parent);
  }
  return path;
}
