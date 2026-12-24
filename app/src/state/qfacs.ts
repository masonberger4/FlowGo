// The qFACS screen: the setup stored in the workspace, and the last run's results.
// A store of its own, made from the main store, like the compensation screen's.

import { useSyncExternalStore } from "react";
import { errorMessage, type WorkspaceState } from "../engine/types";
import { EditQueue } from "./editQueue";
import type { Store } from "./store";

// ---- what the engine sends (crates/flowgo-qfacs, crates/flowgo-app/src/qfacs.rs) ----

export interface Experiment {
  experiment_id: string;
  pe_parameter: string;
  live_gate: string;
  min_live_events: number | null;
  bead_r2_min: number | null;
  saturation_k: number | null;
  fixed_after_staining: boolean;
}

export interface BeadRun {
  bead_run: string;
  kit_lot: string;
  pe: [number, number, number, number];
}

export interface Reagent {
  name: string;
  target: string;
  is_isotype: boolean;
  host: string;
  isotype: string;
  fp_ratio: number | null;
  valency: number | null;
  mw_kda: number | null;
  matched_isotype: string | null;
  clone: string;
  catalog: string;
  lot: string;
}

export interface LayoutLine {
  plate_id: string;
  row: string;
  cell_line: string;
  reagent: string;
  top_conc_ug_ml: number;
  dilution_factor: number;
  first_col: number;
  n_points: number;
  blank_cols: number[];
}

export interface Setup {
  experiment: Experiment;
  beads: BeadRun[];
  reagents: Reagent[];
  cell_lines: { cell_line: string; source_id: string }[];
  plates: { plate_id: string; bead_run: string }[];
  layout: LayoutLine[];
}

export interface PlateSamples {
  plate_id: string;
  samples: number[];
}

export interface BeadSource {
  bead_run: string;
  sample: number | null;
  gates: [string, string, string, string];
}

export interface QfacsConfig {
  v: number;
  setup: Setup;
  source: string;
  plates: PlateSamples[];
  beads: BeadSource[];
}

export interface Issue {
  level: "error" | "warning";
  section: string;
  index: number | null;
  message: string;
}

export interface QfacsView {
  config: QfacsConfig;
  stored: boolean;
  issues: Issue[];
  populations: string[];
  parameters: string[];
  done: boolean;
  label: string | null;
  state: WorkspaceState | null;
}

export type Role = "titration" | "blank";

export interface Well {
  plate_id: string;
  well: string;
  row: string;
  col: number;
  cell_line: string;
  reagent: string | null;
  conc_ug_ml: number;
  role: Role;
  point: number | null;
  layout_line: number;
}

export interface WellResult {
  well: Well;
  sample: string | null;
  count: number | null;
  gmfi: number | null;
  pe: number | null;
  blank_pe: number | null;
  net_pe: number | null;
  abc: number | null;
  iso_abc: number | null;
  iso_name: string | null;
  specific: number | null;
  flags: string[];
}

export type Model = "Isotype" | "NS";

export interface FitResult {
  n: number;
  model: Model;
  bmax: number | null;
  kd: number | null;
  bmax_ci: [number, number] | null;
  kd_ci: [number, number] | null;
  r2: number | null;
  nd: boolean;
  flags: string[];
  ns: number | null;
}

export interface FitRow {
  cell_line: string;
  reagent: string;
  plates: string[];
  points: [number, number][];
  fit: FitResult;
  antigens: number | null;
  top_conc: number | null;
  kd_nm: number | null;
  saturation: string;
  flags: string[];
  model: Model;
  ns_vs_iso: number | null;
}

export interface BeadCurve {
  bead_run: string;
  pe: [number, number, number, number];
  gmfi: [number, number, number, number];
  slope: number;
  intercept: number;
  r2: number;
  recovery: [number, number, number, number];
  qc: string;
}

export interface Results {
  issues: Issue[];
  notes: string[];
  beads: BeadCurve[];
  wells: WellResult[];
  fits: FitRow[];
  settings: {
    min_live_events: number;
    bead_r2_min: number;
    saturation_k: number;
  };
}

export interface SampleUse {
  sample: number;
  name: string;
  plate: string;
  well: string | null;
  used: string;
}

export interface RunReply {
  results: Results;
  samples: SampleUse[];
  bead_samples: Record<string, string>;
  problems: string[];
}

interface ExportReply {
  path: string;
  fits: number;
  wells: number;
  problems: string[];
}

/** The reply of `gates.auto.beads`: the four gates on the peaks of a bead sample. */
export interface AutoBeadsReport {
  state: WorkspaceState;
  name: string;
  gates: { name: string; events: number }[];
  /** What is worth a look, in words. */
  review: string[];
}

export interface GroupChoice {
  id: number;
  name: string;
  members: number[];
}

// ---- the store ----

export interface QfacsState {
  open: boolean;
  view: QfacsView | null;
  groups: GroupChoice[];
  run: RunReply | null;
  running: boolean;
  /** Why the last load or run failed. */
  problem: string | null;
  /** The plate whose layout is shown. */
  plate: string | null;
}

const START: QfacsState = {
  open: false,
  view: null,
  groups: [],
  run: null,
  running: false,
  problem: null,
  plate: null,
};

const SETUP_FILTER = [{ name: "Excel workbook", extensions: ["xlsx", "xlsm"] }];

export class QfacsStore {
  private state: QfacsState = START;
  private listeners = new Set<() => void>();
  private asked = 0;
  private edits: EditQueue;
  /** An edit was stored since the analysis last followed the setup. */
  private changed = false;

  constructor(readonly main: Store) {
    this.edits = new EditQueue(main);
  }

  get = (): QfacsState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<QfacsState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  show = (): void => this.set({ open: true });

  hide = (): void => this.set({ open: false });

  reset = (): void => {
    this.asked++;
    this.set({ ...START });
  };

  pickPlate = (plate: string): void => this.set({ plate });

  /** Reads the stored setup again: when the screen opens and after an undo or redo. */
  load = async (): Promise<void> => {
    const asked = ++this.asked;
    const { host } = this.main;
    try {
      const [view, groups] = await Promise.all([
        host.call<QfacsView>("qfacs.get"),
        host
          .call<GroupChoice[]>("groups.list")
          .catch(() => [] as GroupChoice[]),
      ]);
      // An edit on its way is newer than what was read, and shows its own answer.
      if (asked !== this.asked || this.edits.waiting) return;
      const before = this.state.view === null ? null : JSON.stringify(this.state.view.config);
      this.adopt(view);
      this.set({ groups, problem: null });
      // An undo or redo changed the setup: the results follow it.
      if (this.state.run !== null && before !== null && before !== JSON.stringify(view.config)) {
        await this.runAnalysis();
      }
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ problem: errorMessage(error) });
    }
  };

  private adopt(view: QfacsView): void {
    const plates = view.config.setup.plates.map((plate) => plate.plate_id);
    const plate =
      this.state.plate !== null && plates.includes(this.state.plate)
        ? this.state.plate
        : (plates[0] ?? null);
    this.set({ view, plate });
  }

  importSetup = async (): Promise<void> => {
    const paths = await this.main.host.pickFiles({
      title: "Import a qFACS setup workbook",
      filters: SETUP_FILTER,
      multiple: false,
    });
    const path = paths?.[0];
    if (!path) return;
    const view = await this.main.command<QfacsView & { state: WorkspaceState }>(
      "qfacs.import",
      { path },
    );
    if (view === null) return;
    this.adopt(view);
    this.set({ run: null });
    const errors = view.issues.filter(
      (issue) => issue.level === "error",
    ).length;
    this.main.toast(
      errors > 0 ? "error" : "info",
      errors > 0
        ? `Imported the setup with ${errors === 1 ? "1 problem" : `${errors} problems`} to fix.`
        : "Imported the setup.",
    );
    if (errors === 0) await this.runAnalysis();
  };

  /** Saves a blank setup workbook to fill in and import. */
  saveBlankSetup = async (): Promise<void> => {
    const path = await this.main.host.pickSavePath({
      title: "Save a blank qFACS setup workbook",
      defaultName: "qFACS setup.xlsx",
      filters: SETUP_FILTER.slice(0, 1),
    });
    if (path === null) return;
    await this.main.perform("Saving a blank qFACS setup workbook", async () => {
      const saved = await this.main.host.call<{ path: string }>(
        "qfacs.template",
        { path },
      );
      this.main.toast(
        "info",
        "Saved a blank setup workbook. Fill it in, then import it.",
        [saved.path],
      );
    });
  };

  /** Stores a changed setup, as one step of undo, and runs the analysis again. */
  change = async (config: QfacsConfig, label: string): Promise<void> => {
    // Shown at once, so that the next edit is made on top of this one.
    const shown = this.state.view;
    if (shown !== null) this.adopt({ ...shown, config });
    const view = await this.edits.add(() =>
      this.main.command<QfacsView & { state: WorkspaceState }>("qfacs.set", { config, label }),
    );
    if (view?.done) this.changed = true;
    // The last edit has the earlier ones in it, so its answer is the one to show.
    if (this.edits.waiting) return;
    const changed = this.changed;
    this.changed = false;
    if (view === null) await this.load();
    else this.adopt(view);
    if (changed && this.state.run !== null) await this.runAnalysis();
  };

  /**
   * Finds and gates the four peaks of a bead run's sample, as one step of
   * undo. FlowGo refuses, and says why, when it is not sure of them.
   */
  gateBeads = async (bead_run: string): Promise<void> => {
    const report = await this.edits.add(() =>
      this.main.command<AutoBeadsReport>("gates.auto.beads", { bead_run }),
    );
    if (report === null) return;
    const events = report.gates.map((gate) => `${gate.name} ${gate.events.toLocaleString("en-US")}`);
    const doubt = report.review.length > 0 ? " Look at them before you use them: see the details." : "";
    this.main.toast("info", `Gated the four bead peaks of ${report.name}.${doubt}`, [
      `Events: ${events.join(", ")}.`,
      ...report.review.map((reason) => `Worth a look: ${reason}`),
    ]);
    // The setup may be as it was, with other gates behind its names.
    const { run } = this.state;
    if (run !== null) this.set({ run: null });
    await this.load();
    if (run !== null) await this.runAnalysis();
  };

  runAnalysis = async (): Promise<void> => {
    const asked = ++this.asked;
    this.set({ running: true, problem: null });
    try {
      const run = await this.main.host.call<RunReply>("qfacs.run");
      if (asked !== this.asked) return;
      this.set({ run, running: false });
    } catch (error) {
      if (asked !== this.asked) return;
      this.set({ run: null, running: false, problem: errorMessage(error) });
    }
  };

  exportResults = async (): Promise<void> => {
    const id =
      this.state.view?.config.setup.experiment.experiment_id || "qFACS";
    const path = await this.main.host.pickSavePath({
      title: "Export the qFACS results",
      defaultName: `${id} results.xlsx`,
      filters: SETUP_FILTER.slice(0, 1),
    });
    if (path === null) return;
    await this.main.perform("Exporting the qFACS results", async () => {
      const report = await this.main.host.call<ExportReply>("qfacs.export", {
        path,
      });
      this.main.toast(
        "info",
        `Exported the qFACS results: ${report.fits} fits, ${report.wells} wells.`,
        [report.path, ...report.problems],
      );
    });
  };
}

let current: QfacsStore | null = null;

/** The qFACS screen's store, made on first use from the main store. */
export function qfacsStore(main: Store): QfacsStore {
  if (current === null || current.main !== main) current = new QfacsStore(main);
  return current;
}

export function useQfacsState(store: QfacsStore): QfacsState {
  return useSyncExternalStore(store.subscribe, store.get);
}
