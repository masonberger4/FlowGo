// The plate heat map: which samples, population and statistic it shows,
// and the engine's answer. A store of its own, made from the main store.

import { useSyncExternalStore } from "react";
import { errorMessage, type PopulationRow, type ScaleRow, type StatName, type TreeReply } from "../engine/types";
import { heatStat, type HeatReply } from "../ui/heatmap/plate";
import { readHeatColours, type HeatColours } from "../ui/heatmap/schemes";

import { EXPORT_FORMATS, type ExportFormat, type ExportReport } from "./layouts";
import type { Store } from "./store";

export interface HeatmapState {
  open: boolean;
  /** The set of samples: `all`, `plate:<name>` or `group:<id>`. */
  source: string;
  /** The population's names from the top of the tree. Empty is all events. */
  path: string[];
  stat: StatName;
  /** The parameter's short name, for a statistic of a parameter. */
  parameter: string | null;
  /** The populations to choose from: those of the first sample that has any. */
  populations: PopulationRow[];
  /** The parameters to choose from: those of the first sample. */
  parameters: ScaleRow[];
  reply: HeatReply | null;
  loading: boolean;
  /** Why there is no plate, when the engine refused. */
  problem: string | null;
  /** The sample whose well is picked. */
  picked: number | null;
  /** The colour scheme, by its key. */
  scheme: string;
  /** True when the scheme runs the other way round. */
  reversed: boolean;
}

const STORED = "flowgo.heatmap.colours";

/** The colours chosen the last time. They are a preference of this computer, not part of a workspace. */
function recall(): HeatColours {
  try {
    return readHeatColours(window.localStorage.getItem(STORED));
  } catch {
    return readHeatColours(null);
  }
}

function remember(colours: HeatColours): void {
  try {
    window.localStorage.setItem(STORED, JSON.stringify(colours));
  } catch {
    // Without storage the choice lasts as long as the window.
  }
}

const START: HeatmapState = {
  open: false,
  source: "all",
  path: [],
  stat: "count",
  parameter: null,
  populations: [],
  parameters: [],
  reply: null,
  loading: false,
  problem: null,
  picked: null,
  scheme: readHeatColours(null).scheme,
  reversed: false,
};

/** A name without the characters Windows refuses in a file's name. */
const fileName = (name: string): string => name.replace(/[<>:"/\\|?*]+/g, "-");

/** How many samples are looked through for one that has populations. */
const TREES_TRIED = 8;

export class HeatmapStore {
  private state: HeatmapState = { ...START, ...recall() };
  private listeners = new Set<() => void>();
  private asked = 0;
  private samples: number[] = [];

  constructor(readonly main: Store) {}

  get = (): HeatmapState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<HeatmapState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  show = (): void => this.set({ open: true });

  hide = (): void => this.set({ open: false });

  /** Forgets everything, for a workspace that was closed or changed for another. */
  reset = (): void => {
    this.asked++;
    this.samples = [];
    // The colours are the person's, not the workspace's, so they stay.
    this.set({ ...START, scheme: this.state.scheme, reversed: this.state.reversed });
  };

  setSource = (source: string): void => this.set({ source, picked: null });

  setPath = (path: string[]): void => {
    this.set({ path });
    void this.compute();
  };

  setStat = (stat: StatName): void => {
    const wanted = heatStat(stat).parameter;
    const parameter = wanted ? (this.state.parameter ?? this.firstMarker()) : this.state.parameter;
    this.set({ stat, parameter });
    void this.compute();
  };

  setParameter = (parameter: string): void => {
    this.set({ parameter });
    void this.compute();
  };

  pick = (sample: number | null): void => this.set({ picked: sample });

  setColours = (colours: Partial<HeatColours>): void => {
    this.set(colours);
    remember({ scheme: this.state.scheme, reversed: this.state.reversed });
  };

  /**
   * Asks where to save and writes the plate there as a picture, with the
   * colours chosen. The kind of file is chosen in the save box. `title` is
   * the line above the plate and `name` the file's suggested name.
   */
  async savePicture(name: string, title: string | null): Promise<void> {
    const { path, stat, parameter, scheme, reversed } = this.state;
    const samples = [...this.samples];
    const formats = Object.keys(EXPORT_FORMATS) as ExportFormat[];
    const file = await this.main.host.pickSavePath({
      title: "Save the heat map as a picture",
      defaultName: `${fileName(name)}.png`,
      filters: formats.map((format) => ({
        name: EXPORT_FORMATS[format].filter,
        extensions: format === "jpg" ? ["jpg", "jpeg"] : [format],
      })),
    });
    if (file === null) return;
    await this.main.perform("Saving the heat map", async () => {
      const report = await this.main.host.call<ExportReport>("plate.export", {
        samples,
        path,
        stat,
        ...(heatStat(stat).parameter ? { parameter } : {}),
        file,
        colors: scheme,
        reversed,
        ...(title === null ? {} : { title }),
      });
      this.main.toast("info", "Saved the heat map as a picture.", [report.path, ...report.warnings]);
    });
  }

  /** A parameter worth starting on: the first with a marker, or else the first. */
  private firstMarker(): string | null {
    const { parameters } = this.state;
    return (parameters.find((row) => row.label) ?? parameters[0])?.name ?? null;
  }

  /**
   * Takes the samples to show, reads what can be chosen for them, and
   * computes the plate. Called when the screen opens and whenever the
   * samples or the workspace change.
   */
  async load(samples: readonly number[]): Promise<void> {
    this.samples = [...samples];
    const asked = ++this.asked;
    const first = this.samples[0];
    if (first === undefined) {
      this.set({ populations: [], parameters: [], reply: { cells: [], low: null, high: null }, loading: false, problem: null });
      return;
    }
    this.set({ loading: true, problem: null });
    const { host } = this.main;
    const parameters = await host.call<ScaleRow[]>("scales.list", { sample: first }).catch(() => [] as ScaleRow[]);
    let populations: PopulationRow[] = [];
    for (const sample of this.samples.slice(0, TREES_TRIED)) {
      const tree = await host.call<TreeReply>("gates.tree", { sample }).catch(() => null);
      if (asked !== this.asked) return;
      if (tree && tree.populations.length > 0) {
        populations = tree.populations;
        break;
      }
    }
    if (asked !== this.asked) return;
    this.set({ parameters, populations });
    // A parameter the samples no longer have gives way to one they do.
    const { stat, parameter } = this.state;
    if (heatStat(stat).parameter && !parameters.some((row) => row.name === parameter)) {
      this.set({ parameter: this.firstMarker() });
    }
    await this.compute();
  }

  private async compute(): Promise<void> {
    const asked = ++this.asked;
    const { path, stat, parameter } = this.state;
    const wanted = heatStat(stat).parameter;
    if (this.samples.length === 0 || (wanted && parameter === null)) {
      this.set({ reply: { cells: [], low: null, high: null }, loading: false, problem: null });
      return;
    }
    this.set({ loading: true, problem: null });
    try {
      const reply = await this.main.host.call<HeatReply>("plate.heatmap", {
        samples: this.samples,
        path,
        stat,
        ...(wanted ? { parameter } : {}),
      });
      if (asked !== this.asked) return;
      this.set({ reply, loading: false });
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ reply: null, loading: false, problem: errorMessage(error) });
    }
  }
}

let current: HeatmapStore | null = null;

/** The heat map's store, made on first use from the main store. */
export function heatmapStore(main: Store): HeatmapStore {
  if (current === null || current.main !== main) current = new HeatmapStore(main);
  return current;
}

export function useHeatmapState(store: HeatmapStore): HeatmapState {
  return useSyncExternalStore(store.subscribe, store.get);
}
