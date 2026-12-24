// Plate maps: the dialog's input, and what the engine makes of it
// (crates/flowgo-app/src/platemap.rs). Every change of the input is read
// again by the engine, and nothing is stored before "Apply". A store of its
// own, made from the main store, like the keywords dialog's.

import { useSyncExternalStore } from "react";
import { errorMessage, type WorkspaceState } from "../engine/types";
import type { Store } from "./store";

export interface MapColumn {
  /** The column's name in the map. */
  from: string;
  /** The keyword it sets. */
  name: string;
  used: boolean;
  /** How many different values the samples get. */
  values: number;
}

export interface MapRow {
  sample: number;
  name: string;
  well: string | null;
  plate: string | null;
  /** One for each column that is used, in order. */
  values: (string | null)[];
}

export interface MapPreview {
  sheets: string[];
  sheet: string | null;
  shape: "list" | "layout";
  columns: MapColumn[];
  rows: MapRow[];
  samples: number;
  changes: { set: number; replaced: number; cleared: number; same: number };
  problems: string[];
  notes: string[];
}

interface MapReport {
  done: boolean;
  label: string | null;
  state: WorkspaceState;
  columns: string[];
  matched: number;
}

export interface PlateMapState {
  open: boolean;
  /** The pasted map. Empty when a file is read. */
  text: string;
  /** The file that is read, in place of the text. */
  path: string | null;
  sheet: string | null;
  /** The set of samples: `all`, `selected`, `plate:<name>` or `group:<id>`. */
  source: string;
  everyPlate: boolean;
  /** The columns as the person changed them; null for all of them as they are. */
  columns: MapColumn[] | null;
  preview: MapPreview | null;
  /** Why there is no preview. */
  problem: string | null;
  loading: boolean;
}

const START: PlateMapState = {
  open: false,
  text: "",
  path: null,
  sheet: null,
  source: "all",
  everyPlate: false,
  columns: null,
  preview: null,
  problem: null,
  loading: false,
};

/** The wait after a key before the map is read, in milliseconds. */
const PAUSE = 250;

const MAP_FILES = [{ name: "Excel, CSV or text", extensions: ["xlsx", "xls", "xlsm", "csv", "tsv", "txt"] }];

export class PlateMapStore {
  private state: PlateMapState = START;
  private listeners = new Set<() => void>();
  private samples: number[] = [];
  private asked = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(private readonly main: Store) {}

  get = (): PlateMapState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<PlateMapState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  show = (): void => {
    const { selected } = this.main.get();
    this.set({ ...START, open: true, source: selected.size > 1 ? "selected" : "all" });
  };

  hide = (): void => {
    this.forget();
    this.set(START);
  };

  /** Drops an answer that is still on its way. */
  private forget(): void {
    this.asked++;
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  setText = (text: string): void => {
    this.set({ text, path: null, sheet: null, columns: null });
    this.read(PAUSE);
  };

  chooseFile = async (): Promise<void> => {
    const paths = await this.main.host.pickFiles({ title: "Choose a plate map", filters: MAP_FILES, multiple: false });
    const path = paths?.[0];
    if (path === undefined) return;
    this.set({ path, text: "", sheet: null, columns: null });
    this.read();
  };

  setSheet = (sheet: string): void => {
    this.set({ sheet, columns: null });
    this.read();
  };

  setSource = (source: string): void => this.set({ source, everyPlate: false });

  setEveryPlate = (everyPlate: boolean): void => {
    this.set({ everyPlate });
    this.read();
  };

  setColumn = (from: string, change: Partial<Pick<MapColumn, "name" | "used">>): void => {
    const columns = this.state.columns ?? this.state.preview?.columns ?? [];
    this.set({ columns: columns.map((column) => (column.from === from ? { ...column, ...change } : column)) });
    this.read(PAUSE);
  };

  /** The samples of the chosen set. The map is read again for them. */
  setSamples = (samples: number[]): void => {
    this.samples = samples;
    this.read();
  };

  private arguments(): Record<string, unknown> {
    const { text, path, sheet, everyPlate, columns } = this.state;
    return {
      ...(path === null ? { text } : { path, ...(sheet === null ? {} : { sheet }) }),
      samples: this.samples,
      every_plate: everyPlate,
      ...(columns === null
        ? {}
        : { columns: columns.filter((column) => column.used).map(({ from, name }) => ({ from, name })) }),
    };
  }

  private read(wait = 0): void {
    this.forget();
    const { open, text, path } = this.state;
    if (!open) return;
    if (path === null && text.trim() === "") {
      this.set({ preview: null, problem: null, loading: false });
      return;
    }
    const asked = this.asked;
    this.set({ loading: true });
    this.timer = setTimeout(() => {
      this.main.host.call<MapPreview>("platemap.read", this.arguments()).then(
        (preview) => {
          if (asked === this.asked) this.set({ preview, problem: null, loading: false });
        },
        (error: unknown) => {
          if (asked === this.asked) this.set({ preview: null, problem: errorMessage(error), loading: false });
        },
      );
    }, wait);
  }

  /** Sets what the map says, as one step of undo, and closes the dialog. */
  async apply(): Promise<void> {
    const report = await this.main.command<MapReport>("platemap.apply", this.arguments());
    if (report === null) return;
    this.main.toast(
      "info",
      report.done
        ? `Set ${report.columns.join(", ")} on ${report.matched.toLocaleString("en-US")} samples.`
        : "The samples had these values already.",
    );
    this.hide();
  }

  /** Writes the chosen samples as an Excel list to fill in. */
  async saveList(): Promise<void> {
    const path = await this.main.host.pickSavePath({
      title: "Save a list of the samples to fill in",
      defaultName: "Plate map.xlsx",
      filters: [{ name: "Excel workbook", extensions: ["xlsx"] }],
    });
    if (path === null) return;
    try {
      const written = await this.main.host.call<{ path: string; rows: number }>("platemap.write", {
        path,
        samples: this.samples,
      });
      this.main.toast("info", `Saved ${written.path}. Fill it in, save it, and choose it here.`);
    } catch (error) {
      this.main.toast("error", errorMessage(error));
    }
  }
}

const stores = new WeakMap<Store, PlateMapStore>();

export function plateMapStore(main: Store): PlateMapStore {
  let store = stores.get(main);
  if (store === undefined) {
    store = new PlateMapStore(main);
    stores.set(main, store);
  }
  return store;
}

export function usePlateMapState(store: PlateMapStore): PlateMapState {
  return useSyncExternalStore(store.subscribe, store.get);
}
