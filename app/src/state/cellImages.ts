// The cell image gallery: which population's images it shows, from which
// folder or zip file, and the engine's list of them. A store of its own, made from the
// main store. The pixels themselves are fetched by the gallery as it draws.

import { useSyncExternalStore } from "react";
import { errorMessage } from "../engine/types";

import type { Store } from "./store";

/** What `images.list` answers (crates/flowgo-app/src/images.rs). */
export interface ImageList {
  image_sample: string;
  images: number;
  first: number;
  numbering: "asked" | "found" | "assumed";
  population_events: number;
  with_images: number;
  past_end: number;
  events: { row: number; file: string }[];
  channels: string[];
}

export interface CellImagesState {
  open: boolean;
  sample: number | null;
  sampleName: string;
  population: number | null;
  populationName: string;
  /** The folder or the zip file of the images, or null until one is chosen. */
  folder: string | null;
  /** The image number of the first event, or null to let the engine read it from the folder. */
  first: 0 | 1 | null;
  /** Events with images skipped before the page. */
  offset: number;
  pageSize: number;
  list: ImageList | null;
  loading: boolean;
  problem: string | null;
}

const START: CellImagesState = {
  open: false,
  sample: null,
  sampleName: "",
  population: null,
  populationName: "",
  folder: null,
  first: null,
  offset: 0,
  pageSize: 24,
  list: null,
  loading: false,
  problem: null,
};

export interface ShowCells {
  sample: number;
  sampleName: string;
  population: number | null;
  populationName: string;
}

export class CellImagesStore {
  private state: CellImagesState = START;
  private listeners = new Set<() => void>();
  private asked = 0;
  /** The folder or zip file last used for each sample, for this run of the app. */
  private folders = new Map<number, string>();

  constructor(readonly main: Store) {}

  get = (): CellImagesState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<CellImagesState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Opens the gallery on a population. It asks for the images when the sample has none yet. */
  show = async (what: ShowCells): Promise<void> => {
    const folder = this.folders.get(what.sample) ?? null;
    this.asked++;
    this.set({ ...START, ...what, open: true, folder, pageSize: this.state.pageSize });
    await this.load();
  };

  hide = (): void => {
    this.asked++;
    this.set({ open: false, list: null, loading: false });
  };

  /** Forgets everything, for a workspace that was closed or changed for another. */
  reset = (): void => {
    this.asked++;
    this.folders.clear();
    this.set({ ...START });
  };

  /** Asks for a folder of images, or for a zip file, which is read without unpacking it. */
  choose = async (kind: "folder" | "zip"): Promise<void> => {
    const { sample, sampleName } = this.state;
    if (sample === null) return;
    const picked =
      kind === "folder"
        ? await this.main.host.pickFolder({ title: `Choose the folder of the cell images of ${sampleName}` })
        : ((
            await this.main.host.pickFiles({
              title: `Choose the zip file of the cell images of ${sampleName}`,
              filters: [{ name: "Zip files", extensions: ["zip"] }],
              multiple: false,
            })
          )?.[0] ?? null);
    if (picked === null) return;
    this.folders.set(sample, picked);
    // The gallery may have been closed or moved to another sample meanwhile.
    if (!this.state.open || this.state.sample !== sample) return;
    this.set({ folder: picked, list: null, offset: 0, first: null });
    await this.load();
  };

  setFirst = (first: 0 | 1 | null): Promise<void> => {
    this.set({ first, offset: 0 });
    return this.load();
  };

  setPageSize = (pageSize: number): Promise<void> => {
    this.set({ pageSize, offset: 0 });
    return this.load();
  };

  page = (step: number): Promise<void> => {
    const { offset, pageSize, list } = this.state;
    const total = list?.with_images ?? 0;
    const next = Math.min(Math.max(0, offset + step * pageSize), Math.max(0, total - 1));
    if (next === offset) return Promise.resolve();
    this.set({ offset: Math.floor(next / pageSize) * pageSize });
    return this.load();
  };

  private async load(): Promise<void> {
    const { sample, population, folder, first, offset, pageSize } = this.state;
    if (sample === null || folder === null) return;
    const asked = ++this.asked;
    this.set({ loading: true, problem: null });
    try {
      const list = await this.main.host.call<ImageList>("images.list", {
        sample,
        population,
        folder,
        offset,
        limit: pageSize,
        ...(first === null ? {} : { first }),
      });
      if (asked !== this.asked) return;
      this.set({ list, loading: false });
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ list: null, loading: false, problem: errorMessage(error) });
    }
  }
}

let current: CellImagesStore | null = null;

/** The gallery's store, made on first use from the main store. */
export function cellImagesStore(main: Store): CellImagesStore {
  if (current === null || current.main !== main) current = new CellImagesStore(main);
  return current;
}

export function useCellImagesState(store: CellImagesStore): CellImagesState {
  return useSyncExternalStore(store.subscribe, store.get);
}
