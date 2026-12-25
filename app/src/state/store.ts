// The interface's state, in one place. Components read it with
// `useAppState` and change it only through the store's actions, each of
// which is one engine command and what follows from its answer.

import { chosenAxes, gateAxes, onAxes } from "../plot/axes";
import type { HistogramY, PlotKind } from "../plot/paint";
import { autoOutcome } from "../plot/plateGates";
import { useSyncExternalStore } from "react";
import {
  type AutoPlateReport,
  type AutoStepSpec,
  type AddReport,
  type AppInfo,
  errorMessage,
  type GateReport,
  type GateSpec,
  type MemoryReport,
  type SampleRow,
  type ScaleSpec,
  type StepReport,
  type TreeReply,
  type WorkspaceState,
} from "../engine/types";
import { forWorkspace } from "../host/workspace";
import type { Host } from "../host";
import { findPath, pathOf } from "./tree";
import { unsavedForFlowJo } from "./unsaved";

export interface Toast {
  id: number;
  tone: "info" | "error";
  text: string;
  /** More lines, shown when the toast is opened. */
  detail: string[];
}

export type PlotMode = "one" | "path" | "wells";
/** `fit` makes the wells of a plate as large as the window has room for. */
export type TileSize = "fit" | "small" | "medium" | "large";

export interface PlotSetup {
  /** The parameters on the x and y axes, by panel and by name, so that stepping through a plate keeps them. */
  axes: Record<string, [string, string]>;
  kind: PlotKind;
  /** The plot type to go back to from a histogram. */
  grid: PlotKind;
  histogramY: HistogramY;
  /** One plot, each gate on the way to the picked population, or the same plot for many samples. */
  mode: PlotMode;
  /** How large the plots are when there are several. */
  tiles: TileSize;
  /** The sample whose events lie in grey behind the plot. It stays while stepping through samples. */
  control: number | null;
}

const PLOT: PlotSetup = {
  axes: {},
  kind: "density",
  grid: "density",
  histogramY: "count",
  mode: "one",
  tiles: "medium",
  control: null,
};

export interface AppState {
  /** The first answer from the engine has arrived. */
  ready: boolean;
  /** The engine could not be reached at all. */
  fatal: string | null;
  info: AppInfo | null;
  workspace: WorkspaceState;
  samples: SampleRow[];
  selected: ReadonlySet<number>;
  /** The sample the plot shows. */
  focus: number | null;
  /** The gating tree of the sample in focus, with its counts. */
  tree: TreeReply | null;
  /** The population whose events the plot shows. Null is all events. */
  view: number | null;
  /** The population picked in the gating tree or on the plot. */
  picked: number | null;
  /** The gate last moved, and the sample it was moved on, until it is applied to others or let be. */
  moved: { sample: number; name: string } | null;
  /** How the plot is set up. It is kept while another screen is open. */
  plot: PlotSetup;
  /** What the engine is doing, when it takes long enough to say. */
  busy: string | null;
  toasts: Toast[];
  memory: MemoryReport | null;
  /** Files are being dragged over the window. */
  dropping: boolean;
  /** The person closed the window with changes not saved for FlowJo: ask first. */
  closing: boolean;
}

const CLOSED: WorkspaceState = {
  open: false,
  path: null,
  name: null,
  revision: 0,
  samples: 0,
  events: 0,
  undo: null,
  redo: null,
};

const FCS_FILTER = [{ name: "FCS files", extensions: ["fcs"] }];

function plural(count: number, one: string, many: string): string {
  return `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;
}

export class Store {
  private state: AppState = {
    ready: false,
    fatal: null,
    info: null,
    workspace: CLOSED,
    samples: [],
    selected: new Set(),
    focus: null,
    tree: null,
    view: null,
    picked: null,
    moved: null,
    plot: PLOT,
    busy: null,
    toasts: [],
    memory: null,
    dropping: false,
    closing: false,
  };
  private listeners = new Set<() => void>();
  private nextToast = 1;
  /** The parameters of the sample on the plot, as the plot last read them. */
  private parameters: { sample: number; rows: readonly { index: number; name: string }[] } | null = null;
  /** The gate `openGate` is to show, until its sample's gating tree and parameters are here. */
  private opening: { sample: number; population: number } | null = null;
  /** Another workspace was opened while an action was running here: see `sync`. */
  private behind = false;
  /** Counts the gating trees asked for, so a late answer is not shown. */
  private treeAsked = 0;

  /** What closes the app once the question on closing is answered, when it is not the window. */
  private leaving: (() => void) | null = null;

  readonly host: Host;

  constructor(host: Host) {
    this.host = forWorkspace(host, () => this.state.workspace.path);
  }

  get = (): AppState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<AppState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  // ---- toasts ----

  toast(tone: Toast["tone"], text: string, detail: string[] = []): void {
    const toast: Toast = { id: this.nextToast++, tone, text, detail };
    this.set({ toasts: [...this.state.toasts.slice(-3), toast] });
    // A plain confirmation leaves by itself. Errors and anything with
    // details stay until dismissed.
    if (tone === "info" && detail.length === 0) {
      window.setTimeout(() => this.dismiss(toast.id), 5000);
    }
  }

  dismiss = (id: number): void => {
    this.set({ toasts: this.state.toasts.filter((toast) => toast.id !== id) });
  };

  // ---- plumbing ----

  /** Runs one action: shows what is happening, and shows what went wrong. */
  private async run(busy: string | null, action: () => Promise<void>): Promise<void> {
    if (this.state.busy !== null) return;
    this.set({ busy });
    try {
      await action();
    } catch (error) {
      this.toast("error", errorMessage(error));
      // The engine reloads a workspace that changed under it, so show that.
      await this.reload().catch(() => {});
    } finally {
      this.set({ busy: null });
      void this.refreshMemory();
      if (this.behind) {
        this.behind = false;
        await this.sync().catch(() => {});
      }
    }
  }

  /** Takes a new workspace state and loads the sample list when it changed. */
  private async follow(workspace: WorkspaceState): Promise<void> {
    const before = this.state.workspace;
    const changed = workspace.path !== before.path || workspace.revision !== before.revision;
    if (!changed) {
      this.set({ workspace });
      return;
    }
    const samples = workspace.open ? await this.host.call<SampleRow[]>("samples.list") : [];
    const ids = new Set(samples.map((sample) => sample.id));
    const sameFile = workspace.path === before.path;
    const selected = new Set(sameFile ? [...this.state.selected].filter((id) => ids.has(id)) : []);
    const focus = sameFile && this.state.focus !== null && ids.has(this.state.focus) ? this.state.focus : null;
    // Another workspace starts with the usual plot.
    this.set({ workspace, samples, selected, focus, ...(sameFile ? {} : { plot: PLOT, moved: null }) });
    this.host.setTitle(workspace.name ? `${workspace.name} - FlowGo` : "FlowGo");
    await this.loadTree();
  }

  /**
   * Loads the gating tree of the sample in focus. The populations shown and
   * picked are kept by their names, since each sample has ids of its own:
   * stepping through a plate stays on "Cells / Singlets".
   */
  private async loadTree(): Promise<void> {
    const asked = ++this.treeAsked;
    const { focus } = this.state;
    if (focus === null) {
      this.set({ tree: null, view: null, picked: null });
      return;
    }
    let tree: TreeReply;
    try {
      tree = await this.host.call<TreeReply>("gates.tree", { sample: focus });
    } catch (error) {
      if (asked === this.treeAsked) {
        this.set({ tree: null, view: null, picked: null });
        this.toast("error", errorMessage(error));
      }
      return;
    }
    if (asked !== this.treeAsked) return;
    // Read now, not before the tree was asked for: a population shown or
    // picked while the answer was on its way is the one to keep.
    const { tree: before, view, picked } = this.state;
    const keep = (id: number | null) => {
      if (id === null || before === null) return null;
      // A sample keeps its ids, so a renamed population stays shown and picked.
      if (before.sample === tree.sample && tree.populations.some((population) => population.id === id)) return id;
      return findPath(tree.populations, pathOf(before.populations, id));
    };
    this.set({ tree, view: keep(view), picked: keep(picked) });
    const { opening } = this;
    if (opening?.sample === tree.sample) this.showGate(opening.population);
    // The parameters may come after the tree or before it. The plot turns to the gate once both are here.
    if (opening?.sample !== tree.sample || this.parameters?.sample === tree.sample) this.opening = null;
  }

  private async reload(): Promise<void> {
    const workspace = await this.host.call<WorkspaceState>("workspace.state");
    // Forces the list to load even when the revision is the one we hold.
    this.state = { ...this.state, workspace: { ...this.state.workspace, revision: -1 } };
    await this.follow(workspace);
  }

  async refreshMemory(): Promise<void> {
    try {
      this.set({ memory: await this.host.call<MemoryReport>("memory.stats") });
    } catch {
      // The meter is not worth an error message.
    }
  }

  // ---- actions ----

  async boot(): Promise<void> {
    try {
      const info = await this.host.call<AppInfo>("app.info");
      this.set({ info, memory: info.memory });
      await this.follow(info.state);
      this.set({ ready: true });
    } catch (error) {
      this.set({ ready: true, fatal: errorMessage(error) });
    }
    this.host.onDrop(
      (paths) => void this.dropped(paths),
      (over) => this.set({ dropping: over }),
    );
    this.host.onCloseRequested(async () => this.mayClose());
  }

  // ---- closing the app ----

  /** Lets the window close, or holds it and asks whether to save for FlowJo first. */
  private async mayClose(): Promise<boolean> {
    if (unsavedForFlowJo(this.state.workspace) === null) return true;
    this.set({ closing: true });
    return false;
  }

  /** The person answered the question on closing: close, or keep working. */
  finishClosing = (close: boolean): void => {
    this.set({ closing: false });
    const leave = this.leaving ?? (() => this.host.closeWindow());
    this.leaving = null;
    if (close) leave();
  };

  /** Closes the app by way of `how`, after the same question as when the window is closed. */
  async leave(how: () => Promise<void>): Promise<void> {
    if (await this.mayClose()) await how();
    else this.leaving = () => void how();
  }

  private async refreshRecent(): Promise<void> {
    const info = await this.host.call<AppInfo>("app.info");
    this.set({ info });
  }

  private workspaceFilter() {
    const extension = this.state.info?.workspace_extension ?? "flowgo";
    return [{ name: "FlowGo workspace", extensions: [extension] }];
  }

  newWorkspace = (): Promise<void> =>
    this.run(null, async () => {
      const extension = this.state.info?.workspace_extension ?? "flowgo";
      let path = await this.host.pickSavePath({
        title: "New workspace",
        defaultName: `Untitled.${extension}`,
        filters: this.workspaceFilter(),
      });
      if (path === null) return;
      if (!path.toLowerCase().endsWith(`.${extension}`)) path += `.${extension}`;
      await this.follow(await this.host.call<WorkspaceState>("workspace.create", { path }));
      await this.refreshRecent();
    });

  openWorkspace = (path?: string): Promise<void> =>
    this.run("Opening the workspace", async () => {
      let target = path ?? null;
      if (target === null) {
        const picked = await this.host.pickFiles({
          title: "Open workspace",
          filters: this.workspaceFilter(),
          multiple: false,
        });
        target = picked?.[0] ?? null;
      }
      if (target === null) return;
      await this.follow(await this.host.call<WorkspaceState>("workspace.open", { path: target }));
      await this.refreshRecent();
    });

  /** Writes the open workspace to a second file. The work goes on in the first. */
  saveCopy = (): Promise<void> =>
    this.run("Saving a copy", async () => {
      const { workspace, info } = this.state;
      if (!workspace.open) return;
      const extension = info?.workspace_extension ?? "flowgo";
      let path = await this.host.pickSavePath({
        title: "Save a copy",
        defaultName: `${workspace.name ?? "Untitled"} copy.${extension}`,
        filters: this.workspaceFilter(),
      });
      if (path === null) return;
      if (!path.toLowerCase().endsWith(`.${extension}`)) path += `.${extension}`;
      await this.storing;
      const copy = await this.host.call<{ path: string }>("workspace.copy", { path });
      this.toast("info", `Saved a copy. You are still working in ${workspace.name ?? "this workspace"}.`, [copy.path]);
    });

  closeWorkspace = (): Promise<void> =>
    this.run(null, async () => {
      await this.follow(await this.host.call<WorkspaceState>("workspace.close"));
      await this.refreshRecent();
    });

  forgetRecent = (path: string): Promise<void> =>
    this.run(null, async () => {
      await this.host.call("recent.forget", { path });
      await this.refreshRecent();
    });

  addFiles = async (): Promise<void> => {
    const paths = await this.host.pickFiles({ title: "Add FCS files", filters: FCS_FILTER, multiple: true });
    if (paths !== null) await this.addPaths(paths);
  };

  addFolder = async (): Promise<void> => {
    const folder = await this.host.pickFolder({ title: "Add every FCS file in a folder" });
    if (folder !== null) await this.addPaths([folder]);
  };

  addPaths = (paths: string[]): Promise<void> =>
    this.run("Adding samples", async () => {
      const report = await this.host.call<AddReport>("samples.add", { paths });
      await this.follow(report.state);
      const added = report.added.length;
      if (added > 0) {
        // Show the first new sample, so there is something to look at.
        const first = report.added[0] ?? null;
        this.set({ selected: new Set(first === null ? [] : [first]), focus: first });
        await this.loadTree();
      }
      const skipped = report.skipped.map((entry) => `${entry.path}: ${entry.reason}`);
      if (added === 0 && skipped.length === 0) {
        this.toast("info", "No FCS files were found there.");
      } else if (skipped.length === 0) {
        this.toast("info", `Added ${plural(added, "sample", "samples")}.`);
      } else {
        this.toast(
          added > 0 ? "info" : "error",
          `Added ${plural(added, "sample", "samples")}. ${plural(skipped.length, "file was", "files were")} left out.`,
          skipped,
        );
      }
    });

  // ---- for features kept in files of their own (state/flowjo.ts) ----

  /** Runs an action the way the store's own actions run: one at a time, with what goes wrong shown. */
  perform = (busy: string | null, action: () => Promise<void>): Promise<void> => this.run(busy, action);

  /** Takes the workspace state an engine command sent back, and loads what it changed. */
  adopt = async (workspace: WorkspaceState): Promise<void> => {
    await this.follow(workspace);
    await this.refreshRecent();
  };

  /** Called with a FlowJo workspace (.wsp) that was dropped on the window. */
  onFlowJoDrop: ((path: string) => void) | null = null;

  /** Files dropped on the window: a workspace is opened, anything else is added. */
  private async dropped(paths: string[]): Promise<void> {
    const flowjo = paths.find((path) => path.toLowerCase().endsWith(".wsp"));
    if (flowjo !== undefined && this.onFlowJoDrop !== null) {
      this.onFlowJoDrop(flowjo);
      return;
    }
    const extension = `.${this.state.info?.workspace_extension ?? "flowgo"}`;
    const workspace = paths.find((path) => path.toLowerCase().endsWith(extension));
    if (workspace !== undefined) {
      await this.openWorkspace(workspace);
    } else if (this.state.workspace.open) {
      await this.addPaths(paths);
    } else {
      this.toast("info", "Create or open a workspace first, then drop FCS files on it.");
    }
  }

  removeSelected = (): Promise<void> =>
    this.run(null, async () => {
      const ids = [...this.state.selected];
      if (ids.length === 0) return;
      const report = await this.host.call<StepReport>("samples.remove", { ids });
      await this.follow(report.state);
    });

  /**
   * Catches up with changes made outside the interface, such as an
   * assistant's edits through the tool server.
   */
  sync = async (): Promise<void> => {
    const workspace = await this.host.call<WorkspaceState>("workspace.state");
    const before = this.state.workspace;
    if (workspace.path === before.path) {
      if (workspace.revision !== before.revision) await this.follow(workspace);
      return;
    }
    // An action under way, such as a save dialog, belongs to the workspace
    // on screen. The screen moves on when it is over.
    if (this.state.busy !== null) {
      this.behind = true;
      return;
    }
    await this.adopt(workspace);
    if (workspace.open && before.open) {
      this.toast("info", `${workspace.name} is open now.`, [
        `${before.name} is saved as it was. To go back to it, pick Open… in the workspace menu.`,
      ]);
    }
  };

  undo = (): Promise<void> => this.step("history.undo");
  redo = (): Promise<void> => this.step("history.redo");

  /** Edits shown before the engine has stored them (see editQueue.ts). */
  private storing: Promise<unknown> = Promise.resolve();

  /** Makes an undo or redo wait for `edit`, which must not reject. */
  holdSteps(edit: Promise<unknown>): void {
    this.storing = Promise.all([this.storing, edit]);
  }

  /** Resolves when the engine has stored the edits that are on the screen. */
  async stored(): Promise<void> {
    await this.storing;
  }

  /** How many undos and redos were asked for. */
  private steps = 0;

  private step(command: "history.undo" | "history.redo"): Promise<void> {
    return this.run(null, async () => {
      await this.move<StepReport>(command, {});
    });
  }

  /** Moves the workspace to another state it had: an undo, a redo, or going back to a version. */
  async move<T extends { state: WorkspaceState }>(command: string, args: Record<string, unknown>): Promise<T> {
    this.steps++;
    // Sent sooner, it would undo the step before the edit on the screen.
    await this.storing;
    const report = await this.host.call<T>(command, args);
    this.dismissMoved();
    await this.follow(report.state);
    return report;
  }

  // ---- gates and scales ----

  /** Runs one edit of gates or scales and shows what it changed. */
  private edit(command: string, args: Record<string, unknown>): Promise<GateReport | null> {
    let report: GateReport | null = null;
    return this.run(null, async () => {
      report = await this.host.call<GateReport>(command, args);
      await this.follow(report.state);
    }).then(() => report);
  }

  /**
   * Runs one command that changes the workspace and follows the state it
   * reports, for a feature that keeps a store of its own. Resolves to null
   * when the command was refused.
   */
  command<T extends { state: WorkspaceState }>(command: string, args: Record<string, unknown>): Promise<T | null> {
    let report: T | null = null;
    return this.run(null, async () => {
      report = await this.host.call<T>(command, args);
      await this.follow(report.state);
    }).then(() => report);
  }

  /**
   * Adds a gate to the sample in focus, on the population the plot shows.
   * Resolves to the ids of the new populations: four for a quadrant, none
   * when the gate was refused. `auto` is the point an automatic outline was
   * asked for with, which is kept with the gate.
   */
  async addGate(gate: GateSpec, name?: string, auto?: [number, number]): Promise<number[]> {
    const { focus, view } = this.state;
    if (focus === null) return [];
    const report = await this.edit("gates.add", { sample: focus, name, parent: view, gate, auto });
    const ids = report?.ids ?? [];
    if (ids.length === 1) this.set({ picked: ids[0] ?? null });
    return ids;
  }

  /**
   * Changes outlines of gates of the sample in focus, as one step of undo.
   * `nudge` is for small changes in a row, which are one step together.
   */
  async editGates(edits: { id: number; gate: GateSpec }[], nudge = false): Promise<void> {
    const { focus } = this.state;
    if (focus === null || edits.length === 0) return;
    const names = new Set(
      edits.map(({ id }) => this.current()?.populations.find((population) => population.id === id)?.name),
    );
    const [name] = names;
    const { steps } = this;
    const report = await this.edit("gates.edit", { sample: focus, edits, nudge });
    // An undo can be done before this edit has read the samples again: there is nothing to offer then.
    if (report !== null && steps === this.steps) this.set({ moved: { sample: focus, name: names.size === 1 && name ? name : "A gate" } });
  }

  /** Stops offering to apply the gate that was moved. */
  dismissMoved(): void {
    if (this.state.moved !== null) this.set({ moved: null });
  }

  async renameGate(id: number, name: string): Promise<void> {
    const { focus } = this.state;
    if (focus !== null) await this.edit("gates.rename", { sample: focus, id, name });
  }

  /** Removes populations of the sample in focus, each with what is gated from it. */
  async removeGates(ids: number[]): Promise<void> {
    const { focus } = this.state;
    if (focus !== null && ids.length > 0) await this.edit("gates.remove", { sample: focus, ids });
  }

  /** Copies the gates and scales of the sample in focus to every other sample. */
  async copyGates(): Promise<void> {
    const { focus, samples } = this.state;
    if (focus === null) return;
    const report = await this.edit("gates.copy", { from: focus });
    if (report !== null) this.dismissMoved();
    if (report?.done) this.toast("info", `Applied these gates to ${plural(samples.length - 1, "other sample", "other samples")}.`);
  }

  /**
   * Copies the gates and scales of the sample in focus to the samples
   * named: a plate, a panel or the selection, as one step of undo.
   */
  async copyGatesTo(to: readonly number[]): Promise<void> {
    const { focus } = this.state;
    const others = to.filter((id) => id !== focus);
    if (focus === null || others.length === 0) return;
    const report = await this.edit("gates.copy", { from: focus, to: others });
    if (report !== null) this.dismissMoved();
    if (report?.done) this.toast("info", `Applied these gates to ${plural(others.length, "sample", "samples")}.`);
  }

  /**
   * Places automatic gates on the samples named, each sample's gates fitted
   * to its own events, as one step of undo. The steps name parameters by
   * their positions in the sample in focus. `cellLines` is the plate-map
   * column that tells cell lines apart for the live gate: empty for one line
   * for all, left out for the one the engine finds by name.
   */
  async autoGatePlate(samples: readonly number[], steps: readonly AutoStepSpec[], cellLines?: string): Promise<AutoPlateReport | null> {
    const { focus } = this.state;
    if (focus === null || samples.length === 0 || steps.length === 0) return null;
    let report: AutoPlateReport | null = null;
    const done = await this.run("Auto gating…", async () => {
      report = await this.host.call<AutoPlateReport>("gates.auto.plate", { like: focus, samples, steps, cell_lines: cellLines });
      await this.follow(report.state);
    }).then(() => report);
    if (done === null) return null;
    const { text, notes } = autoOutcome(done);
    this.toast("info", text, notes);
    return done;
  }

  /**
   * Sets the axis scale of a parameter of the sample in focus, or of every
   * sample that has the parameter. Null goes back to FlowGo's default.
   */
  async setScale(parameter: number, scale: ScaleSpec | null, all = false, nudge = false): Promise<void> {
    const { focus } = this.state;
    if (focus !== null) await this.edit("scales.set", { sample: focus, parameter, scale, all, nudge });
  }

  /** Changes how the plot is set up. */
  setPlot(patch: Partial<PlotSetup>): void {
    const plot = { ...this.state.plot, ...patch };
    if (plot.kind !== "histogram") plot.grid = plot.kind;
    this.set({ plot });
  }

  /** Puts parameters on the plot's axes, for every sample of a panel. */
  setAxes(panel: string, axes: [string, string]): void {
    this.setPlot({ axes: { ...this.state.plot.axes, [panel]: axes } });
  }

  /** The plot has read the parameters of its sample. */
  plotted(sample: number, rows: readonly { index: number; name: string }[]): void {
    this.parameters = { sample, rows };
    const { opening } = this;
    if (opening === null || this.current() === null) return;
    this.opening = null;
    // Another population may have been picked since.
    if (opening.sample === sample && this.state.picked === opening.population) this.showGate(opening.population);
  }

  /**
   * Shows the events of a population in the plot, on the axes the next gate
   * was drawn on. Axes that already show one of its gates stay.
   */
  showPopulation(id: number | null): void {
    const inside = (this.current()?.populations ?? [])
      .filter((population) => population.parent === id)
      .map((population) => gateAxes(population.gate))
      .filter((axes) => axes !== null);
    this.set({ view: id });
    this.turnTo(inside);
  }

  /** Picks a population in the gating tree, and shows its gate in the plot it was drawn on. */
  showGate(id: number | null): void {
    this.set({ picked: id });
    const population = this.current()?.populations.find((row) => row.id === id);
    const axes = gateAxes(population?.gate ?? null);
    if (population === undefined || axes === null) return;
    this.set({ view: population.parent });
    this.turnTo([axes]);
  }

  /** The gating tree, when it is the one of the sample in focus. */
  private current(): TreeReply | null {
    const { tree, focus } = this.state;
    return tree !== null && tree.sample === focus ? tree : null;
  }

  /** Turns the plot to the first of these axes, unless it already shows one of them. */
  private turnTo(gates: readonly { x: number; y: number | null }[]): void {
    const { focus, samples, plot } = this.state;
    const wanted = gates[0];
    const sample = samples.find((row) => row.id === focus);
    if (wanted === undefined || sample === undefined || this.parameters?.sample !== focus) return;
    const { rows } = this.parameters;
    const chosen = chosenAxes(rows, plot.axes[sample.panel]);
    if (chosen === null) return;
    const single = plot.kind === "histogram";
    if (gates.some((gate) => onAxes(gate, { x: chosen[0], y: single ? null : chosen[1] }))) return;
    const name = (index: number) => rows.find((row) => row.index === index)?.name;
    const x = name(wanted.x);
    // A histogram has no second parameter, so the one it hides stays.
    const y = name(wanted.y ?? chosen[1]);
    if (x === undefined || y === undefined) return;
    this.setPlot({
      axes: { ...plot.axes, [sample.panel]: [x, y] },
      kind: wanted.y === null ? "histogram" : plot.grid,
    });
  }

  /** Picks a population, in the gating tree or on the plot. */
  pickPopulation(id: number | null): void {
    this.set({ picked: id });
  }

  // ---- selection ----

  /**
   * Selects in the sample list. `order` is the list as it is shown, which
   * a range needs.
   */
  select(id: number, mode: "one" | "toggle" | "range", order: number[]): void {
    const { selected, focus } = this.state;
    if (mode === "toggle") {
      const next = new Set(selected);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      this.set({ selected: next, focus: next.has(id) ? id : (focus !== id ? focus : null) });
      if (this.state.focus !== focus) void this.loadTree();
    } else if (mode === "range" && focus !== null && order.includes(focus)) {
      const from = order.indexOf(focus);
      const to = order.indexOf(id);
      const [low, high] = from < to ? [from, to] : [to, from];
      this.set({ selected: new Set(order.slice(low, high + 1)) });
    } else {
      this.set({ selected: new Set([id]), focus: id });
      if (id !== focus) void this.loadTree();
    }
  }

  /** Puts a sample in focus. A selection that holds it stays. */
  focusSample(id: number): void {
    const { selected, focus } = this.state;
    this.set({ selected: selected.has(id) ? selected : new Set([id]), focus: id });
    if (id !== focus) void this.loadTree();
  }

  /** Opens one sample of several in the single plot. A selection that holds it stays. */
  openSample(id: number): void {
    this.focusSample(id);
    this.setPlot({ mode: "one" });
  }

  /** Selects a sample and shows one of its gates in the plot it was placed on. `order` is as for `select`. */
  openGate(sample: number, population: number, order: number[]): void {
    const here = this.state.focus === sample;
    this.opening = here ? null : { sample, population };
    this.select(sample, "one", order);
    if (here) this.showGate(population);
  }

  /** Shows a sample's FCS file in the system's file manager. */
  showInFolder(sample: SampleRow): Promise<void> {
    return this.run(null, () => this.host.showInFolder(sample.path));
  }

  selectAll(order: number[]): void {
    this.set({ selected: new Set(order) });
  }
}

let current: Store | null = null;

export function installStore(store: Store): void {
  current = store;
}

export function useStore(): Store {
  if (current === null) throw new Error("The store is not installed.");
  return current;
}

export function useAppState(): AppState {
  const store = useStore();
  return useSyncExternalStore(store.subscribe, store.get);
}
