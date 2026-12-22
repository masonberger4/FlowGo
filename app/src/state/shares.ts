// The picked population in every sample: its percent of its parent and its
// count, for the sample list and the wells of a plate, and which samples
// are far from the rest of their plate. A store of its own, made from the
// main store.

import { useSyncExternalStore } from "react";
import type { SampleRow } from "../engine/types";
import type { HeatReply } from "../ui/heatmap/plate";
import type { Store } from "./store";
import { pathOf } from "./tree";

export interface Share {
  /** Percent of its parent. Null when the sample has no such population, or its parent is empty. */
  percent: number | null;
  count: number | null;
}

export interface SharesState {
  /** The population, by its names from the top of the tree. Null when none is picked. */
  path: string[] | null;
  shares: ReadonlyMap<number, Share>;
  /** The samples whose percent is far from the others of their plate. */
  odd: ReadonlySet<number>;
}

const NONE: SharesState = { path: null, shares: new Map(), odd: new Set() };

/** Fewer samples than this do not show what is usual. */
const ENOUGH = 5;
/** How many robust standard deviations from the median is far. */
const FAR = 3.5;
/** Percentage points that are never far, however alike the others are. */
const NEAR = 2;

function median(values: readonly number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = sorted.length >> 1;
  const high = sorted[middle] ?? 0;
  return sorted.length % 2 === 1 ? high : ((sorted[middle - 1] ?? 0) + high) / 2;
}

/**
 * The samples whose percent is far from the median of their plate and
 * panel. How far the others spread is measured by the median distance from
 * that median, which a few bad wells do not move.
 */
export function oddSamples(samples: readonly SampleRow[], shares: ReadonlyMap<number, Share>): Set<number> {
  const plates = new Map<string, { id: number; percent: number }[]>();
  for (const sample of samples) {
    const percent = shares.get(sample.id)?.percent ?? null;
    if (percent === null) continue;
    const key = JSON.stringify([sample.plate, sample.panel]);
    const plate = plates.get(key);
    if (plate === undefined) plates.set(key, [{ id: sample.id, percent }]);
    else plate.push({ id: sample.id, percent });
  }
  const odd = new Set<number>();
  for (const plate of plates.values()) {
    if (plate.length < ENOUGH) continue;
    const usual = median(plate.map((row) => row.percent));
    // 1.4826 makes the median distance a standard deviation for normal data.
    const spread = 1.4826 * median(plate.map((row) => Math.abs(row.percent - usual)));
    const limit = Math.max(FAR * spread, NEAR);
    for (const row of plate) if (Math.abs(row.percent - usual) > limit) odd.add(row.id);
  }
  return odd;
}

/** Samples asked for at a time, so that the engine is free for the plot in between. */
const AT_ONCE = 8;

export class SharesStore {
  private state: SharesState = NONE;
  private listeners = new Set<() => void>();
  /** What the numbers were asked for, and a count so a late answer is dropped. */
  private wanted = "";
  private asked = 0;

  constructor(readonly main: Store) {
    main.subscribe(() => this.sync());
    this.sync();
  }

  get = (): SharesState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(state: SharesState): void {
    this.state = state;
    for (const listener of this.listeners) listener();
  }

  private sync(): void {
    const { workspace, focus, tree, picked } = this.main.get();
    // While the tree of another sample is on its way, the last numbers stay.
    if (focus !== null && tree !== null && tree.sample !== focus) return;
    const path = tree === null || picked === null ? [] : pathOf(tree.populations, picked);
    const wanted = path.length === 0 ? "" : JSON.stringify([workspace.path, workspace.revision, path]);
    if (wanted === this.wanted) return;
    this.wanted = wanted;
    this.asked++;
    if (path.length === 0) {
      this.set(NONE);
      return;
    }
    // After an edit the last numbers of the same population stay until the new ones come.
    const same = JSON.stringify(path) === JSON.stringify(this.state.path);
    if (!same) this.set({ ...NONE, path });
    void this.load(path, this.asked);
  }

  private async load(path: string[], asked: number): Promise<void> {
    const { samples } = this.main.get();
    const present = samples.filter((sample) => !sample.missing);
    const fresh = new Map<number, Share>();
    for (let start = 0; start < present.length; start += AT_ONCE) {
      const ids = present.slice(start, start + AT_ONCE).map((sample) => sample.id);
      const ask = (stat: string) =>
        this.main.host.call<HeatReply>("plate.heatmap", { samples: ids, path, stat }).catch(() => null);
      const count = await ask("count");
      if (asked !== this.asked) return;
      const percent = await ask("freq_parent");
      if (asked !== this.asked) return;
      ids.forEach((id, at) =>
        fresh.set(id, { count: count?.cells[at]?.value ?? null, percent: percent?.cells[at]?.value ?? null }),
      );
      this.set({ ...this.state, shares: new Map([...this.state.shares, ...fresh]) });
    }
    // Only a whole plate shows what is far from it.
    this.set({ path, shares: fresh, odd: oddSamples(samples, fresh) });
  }
}

let current: SharesStore | null = null;

/** The store of the picked population's shares, made on first use from the main store. */
export function sharesStore(main: Store): SharesStore {
  if (current === null || current.main !== main) current = new SharesStore(main);
  return current;
}

export function useShares(main: Store): SharesState {
  const store = sharesStore(main);
  return useSyncExternalStore(store.subscribe, store.get);
}
