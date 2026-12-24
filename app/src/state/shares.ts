// The picked population in every sample: its percent of its parent and its
// count, for the sample list and the wells of a plate, and which samples
// are far from the rest of their plate. A store of its own, made from the
// main store.

import { useSyncExternalStore } from "react";
import type { HeatReply } from "../ui/heatmap/plate";
import { formatPercent } from "../ui/gateTree";
import type { Store } from "./store";
import { pathOf } from "./tree";

export interface Share {
  /** Percent of its parent. Null when the sample has no such population, or its parent is empty. */
  percent: number | null;
  count: number | null;
}

/** A sample far from its plate, as `plate.far` answers (crates/flowgo-app/src/plate_far.rs). */
export interface Far {
  sample: number;
  /** The median percent of its plate. */
  usual: number;
  /** How many percentage points from it are still usual. */
  limit: number;
}

export interface SharesState {
  /** The population, by its names from the top of the tree. Null when none is picked. */
  path: string[] | null;
  shares: ReadonlyMap<number, Share>;
  /** The samples whose percent is far from the others of their plate, which the engine decides. */
  odd: ReadonlyMap<number, Far>;
}

const NONE: SharesState = { path: null, shares: new Map(), odd: new Map() };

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
    const percents = [...fresh].map(([id, share]) => [id, share.percent]);
    const far = await this.main.host.call<Far[]>("plate.far", { shares: percents }).catch(() => []);
    if (asked !== this.asked) return;
    this.set({ path, shares: fresh, odd: new Map(far.map((row) => [row.sample, row])) });
  }
}

let current: SharesStore | null = null;

/** Why a sample is marked, in a line for a tooltip. The menu's math has the rest. */
export function farText(far: Far): string {
  return `more than ${formatPercent(far.limit)} points from the median of its plate, ${formatPercent(far.usual)}%`;
}

/** The store of the picked population's shares, made on first use from the main store. */
export function sharesStore(main: Store): SharesStore {
  if (current === null || current.main !== main) current = new SharesStore(main);
  return current;
}

export function useShares(main: Store): SharesState {
  const store = sharesStore(main);
  return useSyncExternalStore(store.subscribe, store.get);
}
