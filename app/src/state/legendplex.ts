// The LEGENDplex screen's state: the stored setup, the last run and the export.
// The engine is `flowgo-legendplex`; the commands are in crates/flowgo-app/src/legendplex.rs.

import { useSyncExternalStore } from "react";
import { errorMessage, type WorkspaceState } from "../engine/types";
import { EditQueue } from "./editQueue";
import type { Store } from "./store";

export type BeadSet = "A" | "B";

export interface Analyte {
  name: string;
  set: BeadSet;
  bead_id: number;
  top_concentration: number;
  units: string;
  /** This analyte's curve form in place of the plate's; null follows the plate. */
  model?: ModelChoice | null;
}

/** A well left out: of one analyte, or of all with `analyte` null. */
export interface Exclusion {
  well: string;
  analyte: string | null;
}

/** A preloaded BioLegend panel (`flowgo_legendplex::KITS`). */
export interface Kit {
  name: string;
  catalog: string;
  source: string;
  analytes: [string, string][];
}

/** Top standard loaded with a panel until the user enters the lot's value. */
export const KIT_DEFAULT_TOP = 10000;

/** A panel's analytes, as the engine's `Kit::analytes` loads them. */
export function kitAnalytes(kit: Kit): Analyte[] {
  return kit.analytes.map(([name, id]) => ({
    name,
    set: id[0] as BeadSet,
    bead_id: Number(id.slice(1)),
    top_concentration: KIT_DEFAULT_TOP,
    units: "pg/mL",
    model: null,
  }));
}

export interface StandardWell {
  well: string;
  level: number;
}

export interface SampleWell {
  well: string;
  sample: string;
  dilution: number;
}

export type ModelChoice = "auto" | "fourpl" | "fivepl";

export interface Settings {
  model: ModelChoice;
  min_beads: number;
  max_cv: number;
  recovery: [number, number];
  lod_sd: number;
  loq_sd: number;
  show_below_lod: boolean;
}

export interface Setup {
  analytes: Analyte[];
  standard_dilution: number;
  top_level: number;
  standards: StandardWell[];
  samples: SampleWell[];
  excluded: Exclusion[];
  settings: Settings;
}

export type Source = "auto" | "gates";

export interface Channels {
  fsc: string;
  ssc: string;
  classification: string;
  reporter: string;
}

/** Bead gates of a well (`flowgo_legendplex::BeadGates`), on log10 values. */
export interface BeadGates {
  /** Set, center (log FSC, log SSC) and robust sd per axis; the gate is 3.5 sd. */
  scatter: [BeadSet, [number, number], [number, number]][];
  /** Set, bead ID, low and high on log classification. */
  ids: [BeadSet, number, number, number][];
}

/** How many sd from a scatter gate's center an event may be. */
export const GATE_SD = 3.5;

/** A well's thinned events and its gates (`legendplex.events`). */
export interface WellEvents {
  fsc: number[];
  ssc: number[];
  classification: number[];
  events: number;
  gates: BeadGates;
  edited: boolean;
}

/** The bead set of an event under the scatter gates, as the engine sorts it, or null. */
export function scatterSet(gates: BeadGates, lf: number, ls: number): BeadSet | null {
  let best: [BeadSet, number] | null = null;
  for (const [set, c, sd] of gates.scatter) {
    const z = ((lf - c[0]) / Math.max(sd[0], 1e-6)) ** 2 + ((ls - c[1]) / Math.max(sd[1], 1e-6)) ** 2;
    if (z <= GATE_SD * GATE_SD && (best === null || z < best[1])) best = [set, z];
  }
  return best === null ? null : best[0];
}

export interface LegendplexConfig {
  setup: Setup;
  source: Source;
  channels: Channels;
  parent: string;
  gates: Record<string, string>;
  samples: number[];
  edited_gates?: Record<string, BeadGates>;
  reviewed?: string[];
}

export interface LegendplexView {
  config: LegendplexConfig;
  stored: boolean;
  populations: string[];
  parameters: string[];
  done: boolean;
  label: string | null;
  state: WorkspaceState | null;
}

export type Flag =
  | "noData"
  | "noCurve"
  | "lowBeadCount"
  | "belowLod"
  | "belowLowestStandard"
  | "aboveTopStandard"
  | "aboveCurve"
  | "highCv"
  | "poorRecovery"
  | "excluded";

/** The engine's own labels (`Flag::label`), so the screen and the workbook agree. */
export const FLAG_LABELS: Record<Flag, string> = {
  noData: "no data",
  noCurve: "no curve",
  lowBeadCount: "low bead count",
  belowLod: "<LOD",
  belowLowestStandard: "below lowest standard",
  aboveTopStandard: "above top standard",
  aboveCurve: ">curve",
  highCv: "high CV",
  poorRecovery: "poor recovery",
  excluded: "excluded",
};

export interface Curve {
  model: "fourpl" | "fivepl";
  a: number;
  b: number;
  c: number;
  d: number;
  g: number;
  /** Null when every standard has the same MFI. */
  r2: number | null;
  n: number;
  f_test_p: number | null;
}

export interface StandardPoint {
  level: number;
  expected: number;
  mfi_mean: number;
  mfi_cv: number;
  replicates: number;
  back_calculated: number | null;
  recovery: number | null;
  flags: Flag[];
}

export interface AnalyteResult {
  name: string;
  units: string;
  curve: Curve | null;
  standards: StandardPoint[];
  lod_mfi: number | null;
  lod: number | null;
  loq_mfi: number | null;
  loq: number | null;
  lowest_standard: number;
  top_standard: number;
}

export interface WellResult {
  well: string;
  sample: string;
  is_standard: boolean;
  analyte: string;
  mfi: number | null;
  count: number;
  concentration: number | null;
  dilution: number;
  final_concentration: number | null;
  flags: Flag[];
}

export interface SampleResult {
  sample: string;
  analyte: string;
  wells: string[];
  mean: number | null;
  cv: number | null;
  lod: number | null;
  flags: Flag[];
}

export interface Results {
  analytes: AnalyteResult[];
  wells: WellResult[];
  samples: SampleResult[];
  issues: { analyte: string | null; message: string }[];
}

export interface SampleUse {
  sample: number;
  name: string;
  well: string | null;
  used: string;
}

export interface RunReply {
  results: Results;
  measurements: Record<string, Record<string, { mfi: number; count: number }>>;
  gates: Record<string, [BeadGates, number]>;
  samples: SampleUse[];
  problems: string[];
}

interface ExportReply {
  path: string;
  analytes: number;
  wells: number;
  problems: string[];
}

/** The reporter MFI of a fitted curve at a concentration. */
export function curveMfi(curve: Curve, x: number): number {
  const g = curve.model === "fivepl" ? curve.g : 1;
  return curve.d + (curve.a - curve.d) / (1 + (x / curve.c) ** curve.b) ** g;
}

/** A standard's concentration: the top divided by the dilution per level below the top. */
export function standardConcentration(top: number, dilution: number, topLevel: number, level: number): number {
  return level === 0 ? 0 : top / dilution ** (topLevel - level);
}

export const EMPTY_SETUP: Setup = {
  analytes: [],
  standard_dilution: 4,
  top_level: 7,
  standards: [],
  samples: [],
  excluded: [],
  settings: {
    model: "auto",
    min_beads: 100,
    max_cv: 30,
    recovery: [70, 130],
    lod_sd: 2,
    loq_sd: 10,
    show_below_lod: false,
  },
};

export interface LegendplexState {
  open: boolean;
  view: LegendplexView | null;
  run: RunReply | null;
  running: boolean;
  problem: string | null;
  kits: Kit[];
}

const START: LegendplexState = { open: false, view: null, run: null, running: false, problem: null, kits: [] };

export class LegendplexStore {
  private state: LegendplexState = START;
  private listeners = new Set<() => void>();
  private asked = 0;
  private edits: EditQueue;
  /** An edit was stored since the analysis last followed the setup. */
  private changed = false;

  constructor(readonly main: Store) {
    this.edits = new EditQueue(main);
  }

  get = (): LegendplexState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<LegendplexState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  show = (): void => this.set({ open: true });

  hide = (): void => this.set({ open: false });

  reset = (): void => {
    this.asked++;
    this.set({ ...START });
  };

  /** Reads the stored setup again: when the screen opens and after an undo or redo. */
  load = async (): Promise<void> => {
    const asked = ++this.asked;
    try {
      const view = await this.main.host.call<LegendplexView>("legendplex.get");
      // An edit on its way is newer than what was read, and shows its own answer.
      if (asked !== this.asked || this.edits.waiting) return;
      if (this.state.kits.length === 0) {
        const kits = await this.main.host.call<Kit[]>("legendplex.kits");
        if (asked !== this.asked) return;
        this.set({ kits });
      }
      const before = this.state.view === null ? null : JSON.stringify(this.state.view.config);
      this.set({ view, problem: null });
      // An undo or redo changed the setup: the results follow it.
      if (this.state.run !== null && before !== null && before !== JSON.stringify(view.config)) {
        await this.runAnalysis();
      }
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ problem: errorMessage(error) });
    }
  };

  /** Stores a changed setup, as one step of undo, and runs the analysis again. */
  change = async (config: LegendplexConfig, label: string): Promise<void> => {
    // Shown at once, so that the next edit is made on top of this one.
    const shown = this.state.view;
    if (shown !== null) this.set({ view: { ...shown, config } });
    const view = await this.edits.add(() =>
      this.main.command<LegendplexView & { state: WorkspaceState }>("legendplex.set", { config, label }),
    );
    if (view?.done) this.changed = true;
    // The last edit has the earlier ones in it, so its answer is the one to show.
    if (this.edits.waiting) return;
    const changed = this.changed;
    this.changed = false;
    if (view === null) await this.load();
    else this.set({ view });
    if (changed && this.state.run !== null) await this.runAnalysis();
  };

  runAnalysis = async (): Promise<void> => {
    const asked = ++this.asked;
    this.set({ running: true, problem: null });
    try {
      const run = await this.main.host.call<RunReply>("legendplex.run");
      if (asked !== this.asked) return;
      this.set({ run, running: false });
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ run: null, running: false, problem: errorMessage(error) });
    }
  };

  /** A well's thinned events and gates, for the gating review. */
  events = (sample: number, well: string): Promise<WellEvents> =>
    this.main.host.call<WellEvents>("legendplex.events", { sample, well });

  /** The workspace's files with their wells and acquisition times. */
  files = (): Promise<LegendplexFile[]> => this.main.host.call<LegendplexFile[]>("legendplex.files");

  exportResults = async (): Promise<void> => {
    const path = await this.main.host.pickSavePath({
      title: "Export the LEGENDplex results",
      defaultName: "LEGENDplex results.xlsx",
      filters: [{ name: "Excel workbook", extensions: ["xlsx"] }],
    });
    if (path === null) return;
    await this.main.perform("Exporting the LEGENDplex results", async () => {
      const report = await this.main.host.call<ExportReply>("legendplex.export", { path });
      this.main.toast(
        "info",
        `Exported the LEGENDplex results: ${report.analytes} analytes, ${report.wells} wells.`,
        [report.path, ...report.problems],
      );
    });
  };
}

let current: LegendplexStore | null = null;

/** The LEGENDplex screen's store, made on first use from the main store. */
export function legendplexStore(main: Store): LegendplexStore {
  if (current === null || current.main !== main) current = new LegendplexStore(main);
  return current;
}

export function useLegendplexState(store: LegendplexStore): LegendplexState {
  return useSyncExternalStore(store.subscribe, store.get);
}

/** A file the plate can use (`legendplex.files`). */
export interface LegendplexFile {
  sample: number;
  name: string;
  well: string | null;
  acquired: string | null;
}

export type ReplicatePattern = "AABBCC" | "ABCABC";
export type FileOrder = "time" | "column" | "row";

const wellKey = (well: string): [number, number] => [well.charCodeAt(0) - 65, Number(well.slice(1))];

/** Files in acquisition order (files without a time last, by well), or by plate column or row. */
export function orderFiles(files: LegendplexFile[], order: FileOrder): LegendplexFile[] {
  const byWell = (p: LegendplexFile, q: LegendplexFile, columnFirst: boolean): number => {
    if (p.well === null || q.well === null) return (p.well === null ? 1 : 0) - (q.well === null ? 1 : 0);
    const [pr, pc] = wellKey(p.well);
    const [qr, qc] = wellKey(q.well);
    return columnFirst ? pc - qc || pr - qr : pr - qr || pc - qc;
  };
  return [...files].sort((p, q) => {
    if (order === "time") {
      if (p.acquired !== q.acquired) {
        if (p.acquired === null) return 1;
        if (q.acquired === null) return -1;
        return p.acquired < q.acquired ? -1 : 1;
      }
      return byWell(p, q, true);
    }
    return byWell(p, q, order === "column");
  });
}

/**
 * Sample wells for files in order, `replicates` wells per sample: AABBCC puts each sample's
 * replicates one after another; ABCABC runs through every sample once, then again.
 */
export function replicateLayout(
  wells: string[],
  replicates: number,
  pattern: ReplicatePattern,
  prefix: string,
  dilution: number,
): SampleWell[] {
  const n = Math.max(1, Math.round(replicates));
  const count = Math.ceil(wells.length / n);
  return wells.map((well, i) => ({
    well,
    sample: `${prefix}${(pattern === "AABBCC" ? Math.floor(i / n) : i % count) + 1}`,
    dilution,
  }));
}

/**
 * The standard wells given levels by reporter brightness: the brightest wells (mean log MFI over
 * the analytes) take the top level, as many wells per level as the setup has now.
 */
export function orderStandardsByMfi(
  standards: StandardWell[],
  measurements: RunReply["measurements"],
): StandardWell[] {
  const brightness = (well: string): number => {
    const stats = Object.values(measurements[well] ?? {}).filter((s) => s.mfi > 0);
    return stats.length === 0 ? -Infinity : stats.reduce((t, s) => t + Math.log10(s.mfi), 0) / stats.length;
  };
  const levels = standards.map((s) => s.level).sort((p, q) => q - p);
  const wells = standards.map((s) => s.well).sort((p, q) => brightness(q) - brightness(p));
  return wells.map((well, i) => ({ well, level: levels[i] as number }));
}
