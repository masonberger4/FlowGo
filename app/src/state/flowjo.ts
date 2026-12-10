// Opening a FlowJo workspace and saving for FlowJo: the state of the
// import screen and its actions. It sits beside the main store and reaches
// the engine and the workspace through it.

import { useSyncExternalStore } from "react";
import {
  errorMessage,
  type FlowJoImportReport,
  type FlowJoSaveReport,
  type TreeReply,
  type WspPreview,
  type WspSampleRow,
} from "../engine/types";
import type { Store } from "./store";
import { markSavedForFlowJo, savedForFlowJo } from "./unsaved";

const WSP_FILTER = [{ name: "FlowJo workspace", extensions: ["wsp"] }];

/** How FlowGo's counts of the imported populations compare with FlowJo's. */
export interface Tally {
  /** Samples whose counts have been computed. */
  checked: number;
  /** Samples that were imported. */
  samples: number;
  /** Populations with a count on both sides. */
  compared: number;
  /** Of those, the ones whose counts are equal. */
  equal: number;
}

export interface FlowJoState {
  /**
   * closed: the screen is not shown. reading: the file is being read.
   * review: what it holds is shown, nothing is imported yet. importing: the
   * import is running. done: it is in the workspace.
   */
  stage: "closed" | "reading" | "review" | "importing" | "done";
  /** The .wsp file. */
  path: string | null;
  /** Folders the person added to look for the FCS files in. */
  folders: string[];
  /** The folders are being searched again. */
  searching: boolean;
  preview: WspPreview | null;
  /** FlowJo's id of the sample whose gating tree is shown. */
  picked: string | null;
  /** Which samples the list shows. */
  filter: "all" | "missing";
  /** Where the import goes: a new workspace file, or the open workspace. */
  into: "new" | "open";
  /** The new workspace file. */
  target: string;
  report: FlowJoImportReport | null;
  /** FlowGo's counts of each imported sample's populations, by FlowJo's sample id. */
  counts: ReadonlyMap<string, (number | null)[]>;
  tally: Tally | null;
  /** What stopped the import, shown on the screen. */
  error: string | null;
}

const CLOSED: FlowJoState = {
  stage: "closed",
  path: null,
  folders: [],
  searching: false,
  preview: null,
  picked: null,
  filter: "all",
  into: "new",
  target: "",
  report: null,
  counts: new Map(),
  tally: null,
  error: null,
};

/** The last part of a path, whichever way its slashes lean. */
export function baseName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

/** The populations of a FlowJo sample that FlowGo imports, in order. */
export function importedRows(sample: WspSampleRow) {
  return sample.populations.filter((row) => row.problem === undefined);
}

function plural(count: number, one: string, many: string): string {
  return `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;
}

export class FlowJoStore {
  private state: FlowJoState = CLOSED;
  private listeners = new Set<() => void>();
  /** Goes up whenever the screen starts something new, so late answers are dropped. */
  private turn = 0;

  constructor(private readonly store: Store) {
    store.onFlowJoDrop = (path) => void this.open(path);
  }

  get = (): FlowJoState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<FlowJoState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Reads a FlowJo workspace and shows what it holds. Asks for the file when none is given. */
  open = async (path?: string): Promise<void> => {
    if (this.state.stage === "reading" || this.state.stage === "importing") return;
    let wsp = path ?? null;
    if (wsp === null) {
      const picked = await this.store.host.pickFiles({
        title: "Open FlowJo workspace",
        filters: WSP_FILTER,
        multiple: false,
      });
      wsp = picked?.[0] ?? null;
    }
    if (wsp === null) return;
    const turn = ++this.turn;
    this.set({ ...CLOSED, stage: "reading", path: wsp });
    try {
      const preview = await this.store.host.call<WspPreview>("flowjo.inspect", { path: wsp, folders: [] });
      if (turn !== this.turn) return;
      const workspace = this.store.get().workspace;
      this.set({
        stage: "review",
        preview,
        picked: preview.samples[0]?.id ?? null,
        // An empty open workspace is most likely there to be filled.
        into: workspace.open && workspace.samples === 0 ? "open" : "new",
        target: preview.suggested,
      });
    } catch (error) {
      if (turn !== this.turn) return;
      this.set(CLOSED);
      this.store.toast("error", errorMessage(error));
    }
  };

  /** Adds a folder to look for the FCS files in, and searches again. */
  addFolder = async (): Promise<void> => {
    const { path, folders, stage } = this.state;
    if (path === null || stage !== "review") return;
    const folder = await this.store.host.pickFolder({ title: "Look for the FCS files in this folder" });
    if (folder === null || folders.includes(folder)) return;
    const turn = ++this.turn;
    const next = [...folders, folder];
    this.set({ searching: true, error: null });
    try {
      const preview = await this.store.host.call<WspPreview>("flowjo.inspect", { path, folders: next });
      if (turn !== this.turn) return;
      const before = this.state.preview?.found ?? 0;
      this.set({ preview, folders: next, searching: false });
      const more = preview.found - before;
      if (more <= 0) this.store.toast("info", "None of the missing FCS files are in that folder.");
    } catch (error) {
      if (turn !== this.turn) return;
      this.set({ searching: false, error: errorMessage(error) });
    }
  };

  pick = (id: string): void => this.set({ picked: id });

  setFilter = (filter: FlowJoState["filter"]): void => this.set({ filter });

  setInto = (into: FlowJoState["into"]): void => this.set({ into, error: null });

  /** Asks where the new FlowGo workspace goes. */
  chooseTarget = async (): Promise<void> => {
    const extension = this.store.get().info?.workspace_extension ?? "flowgo";
    let target = await this.store.host.pickSavePath({
      title: "New FlowGo workspace",
      defaultName: baseName(this.state.target),
      filters: [{ name: "FlowGo workspace", extensions: [extension] }],
    });
    if (target === null) return;
    if (!target.toLowerCase().endsWith(`.${extension}`)) target += `.${extension}`;
    this.set({ target, into: "new", error: null });
  };

  /** Imports the workspace, then compares FlowGo's counts with FlowJo's. */
  import = async (): Promise<void> => {
    const { path, folders, into, target, stage, preview } = this.state;
    if (path === null || preview === null || stage !== "review") return;
    const turn = ++this.turn;
    this.set({ stage: "importing", error: null });
    try {
      const report = await this.store.host.call<FlowJoImportReport>("flowjo.import", {
        path,
        folders,
        ...(into === "new" ? { target } : {}),
      });
      await this.store.adopt(report.state);
      // The workspace now matches the FlowJo file, so later edits are unsaved.
      markSavedForFlowJo(report.state, path, false);
      const first = report.added[0];
      if (first !== undefined) this.store.select(first, "one", []);
      if (turn !== this.turn) return;
      // Show an imported sample, so its counts can be read against FlowJo's.
      const shown = report.links.find((link) => link.wsp === this.state.picked) ?? report.links[0];
      this.set({
        stage: "done",
        report,
        picked: shown?.wsp ?? this.state.picked,
        filter: "all",
        tally: { checked: 0, samples: report.links.length, compared: 0, equal: 0 },
      });
      void this.check(turn, report, preview);
    } catch (error) {
      if (turn !== this.turn) return;
      this.set({ stage: "review", error: errorMessage(error) });
    }
  };

  /**
   * Evaluates every imported sample and counts how many populations come
   * out with the event count FlowJo stored. One sample at a time, so the
   * interface stays free, and only while the screen is open.
   */
  private async check(turn: number, report: FlowJoImportReport, preview: WspPreview): Promise<void> {
    const samples = new Map(preview.samples.map((sample) => [sample.id, sample]));
    const counts = new Map<string, (number | null)[]>();
    let compared = 0;
    let equal = 0;
    let checked = 0;
    // The sample on show goes first.
    const order = [...report.links].sort(
      (a, b) => Number(b.wsp === this.state.picked) - Number(a.wsp === this.state.picked),
    );
    for (const link of order) {
      let tree: TreeReply;
      try {
        tree = await this.store.host.call<TreeReply>("gates.tree", { sample: link.sample });
      } catch {
        // A sample that cannot be evaluated is counted as checked with nothing compared.
        tree = { sample: link.sample, events: 0, revision: 0, populations: [] };
      }
      if (turn !== this.turn) return;
      const stored = importedRows(samples.get(link.wsp) ?? ({ populations: [] } as unknown as WspSampleRow));
      const mine = stored.map((_, at) => tree.populations[at]?.count ?? null);
      counts.set(link.wsp, mine);
      stored.forEach((row, at) => {
        const count = mine[at] ?? null;
        if (count === null || row.count === null) return;
        compared++;
        if (count === row.count) equal++;
      });
      checked++;
      // The screen is told every few samples: a plate has hundreds.
      if (checked === 1 || checked % 8 === 0 || checked === order.length) {
        this.set({ counts: new Map(counts), tally: { checked, samples: order.length, compared, equal } });
      }
    }
  }

  close = (): void => {
    if (this.state.stage === "importing") return;
    this.turn++;
    this.set(CLOSED);
  };

  /**
   * Writes the open workspace as a .wsp file for FlowJo. Answers whether
   * the file was written: false when the person cancelled or it failed.
   */
  save = async (): Promise<boolean> => {
    let saved = false;
    await this.store.perform("Saving for FlowJo", async () => {
      const workspace = this.store.get().workspace;
      if (!workspace.open) return;
      // A file FlowGo wrote before is offered again; FlowJo's own file never is.
      const before = savedForFlowJo(workspace.path);
      let path = await this.store.host.pickSavePath({
        title: "Save for FlowJo",
        defaultName: before?.written ? before.wsp : `${workspace.name ?? "Workspace"} from FlowGo.wsp`,
        filters: WSP_FILTER,
      });
      if (path === null) return;
      if (!path.toLowerCase().endsWith(".wsp")) path += ".wsp";
      const report = await this.store.host.call<FlowJoSaveReport>("flowjo.save", { path });
      markSavedForFlowJo(this.store.get().workspace, report.path, true);
      saved = true;
      const what = `${plural(report.samples, "sample", "samples")} and ${plural(report.populations, "population", "populations")}`;
      const how =
        report.based_on === null
          ? "written whole"
          : report.changed === 0
            ? `identical to ${baseName(report.based_on)}`
            : `${baseName(report.based_on)} with ${plural(report.changed, "change", "changes")} from FlowGo`;
      this.store.toast("info", `Saved ${baseName(report.path)} for FlowJo: ${what}, ${how}.`, report.notes);
    });
    return saved;
  };
}

let current: FlowJoStore | null = null;

export function installFlowJo(flowjo: FlowJoStore): void {
  current = flowjo;
}

export function useFlowJo(): FlowJoStore {
  if (current === null) throw new Error("The FlowJo store is not installed.");
  return current;
}

export function useFlowJoState(): FlowJoState {
  const flowjo = useFlowJo();
  return useSyncExternalStore(flowjo.subscribe, flowjo.get);
}
