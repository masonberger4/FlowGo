// The compensation screen's state. It lives beside the main store: the
// screen's own choices are here, and every engine command that changes the
// workspace hands its new state to the main store, so undo, redo and the
// sample list stay in one place.

import { useSyncExternalStore } from "react";
import {
  type ChannelReply,
  type CompMethod,
  type CompPreview,
  type CompReport,
  type CompSetup,
  type ControlMap,
  type ControlSpec,
  type ControlUse,
  errorMessage,
  type LostGates,
  type MapEntry,
  type MatrixRow,
  type MatrixSpec,
  type Proposal,
  type Proposed,
  type SampleRow,
  type StoredMatrix,
  type UnmixReply,
  type AskedStain,
} from "../engine/types";
import { type PlateSource, plateSources } from "../ui/heatmap/plate";
import { groupStore } from "./groups";
import type { Store } from "./store";

/** How many series colours there are. A control past them is drawn in grey. */
export const TINTS = 8;

/** A control as the person has set it up. */
export interface ControlDraft {
  sample: number;
  use: ControlUse;
  /** The stain's name as typed. Empty lets FlowGo name it. */
  stain: string;
  /** The stain's detector, or null to let FlowGo find it. */
  detector: string | null;
  /** The control's colour in the chart: 0 to TINTS - 1, or -1 for grey. */
  tint: number;
  /** Why FlowGo took it, when it came from a control map, the samples' names or their cells and not from the person. */
  why?: string;
  /** The name FlowGo gave its color, when it was found in the cells. Controls of one color have the same. */
  color?: string;
}

/**
 * Which samples get the matrix: `all`, `selected`, `none`, or a plate or group by its key in `plateSources`
 * (`plate:<name>`, `group:<id>`).
 */
export type Target = string;

/**
 * Where the controls are taken from: by hand (""), the plate map ("plate-map"), the samples' names ("names"), a
 * control map ("map:<name>"), or what the cells show, of the samples to unmix ("cells") or of the whole workspace ("cells-all").
 */
export type ControlSource = string;

/** Whether the controls come from a look at the cells, which takes some seconds and is for the person to confirm. */
export const fromCells = (source: ControlSource): boolean => source === "cells" || source === "cells-all";

export const PLATE_MAP: ControlSource = "plate-map";

/** The controls the plate map gave for one use, for a line that sums them up. */
export interface TakenFromMap {
  /** The stain's name, or null for the unstained ones. */
  stain: string | null;
  wells: number;
  /** How many of them are not among the samples to unmix. */
  elsewhere: number;
  /** The map's texts with how many wells have each, the most common first. */
  says: [string, number][];
}

/** Sums up what a plate map gave, one entry per use, in the order the controls come. */
export function takenFromMap(proposed: readonly Proposed[]): TakenFromMap[] {
  const taken: TakenFromMap[] = [];
  for (const control of proposed) {
    const stain = control.stain ?? null;
    let row = taken.find((known) => known.stain === stain);
    if (row === undefined) taken.push((row = { stain, wells: 0, elsewhere: 0, says: [] }));
    row.wells++;
    if (control.elsewhere) row.elsewhere++;
    const text = row.says.find(([known]) => known === control.says);
    if (text === undefined) row.says.push([control.says ?? "", 1]);
    else text[1]++;
  }
  for (const row of taken) row.says.sort((a, b) => b[1] - a[1]);
  return taken;
}

export const mapSource = (name: string): ControlSource => `map:${name}`;

export interface CompState {
  /** The screen is showing. */
  open: boolean;
  controls: ControlDraft[];
  /** The detectors of the controls, once the engine has been asked. */
  channels: ChannelReply | null;
  method: CompMethod;
  /** The person picked the method, so the instrument's default no longer sets it. */
  methodPicked: boolean;
  autofluorescence: boolean;
  /** The last answer of the engine, and whether the setup has changed since. */
  preview: CompPreview | null;
  stale: boolean;
  /** The name the matrix is stored under. */
  name: string;
  target: Target;
  /** The samples being unmixed: the plate whose wells a control map is looked up in. Never "none". */
  scope: Target;
  source: ControlSource;
  /** The control maps kept on this computer. */
  maps: ControlMap[];
  /** What the engine said about the controls it took, as sentences. */
  notes: string[];
  /** What the plate map gave, summed up. */
  taken: TakenFromMap[];
  /** What the plate map says that FlowGo cannot read, for the person to answer. */
  unread: AskedStain[];
  /** What the person answered, by the map's text: "unstained", "not a control" or a stain. */
  answers: Record<string, string>;
  /** Samples the person took out of the controls the plate map gave. They stay out when it is asked again. */
  rejected: number[];
  /** What the engine is doing for this screen. */
  working: "run" | "apply" | "edit" | "propose" | "unmix" | null;
  saved: MatrixRow[];
  /** A stored matrix that is being looked at, in place of the preview. */
  viewing: StoredMatrix | null;
  /** The stored matrix the preview was applied as, so that it is not stored twice. */
  storedAs: number | null;
  /** A step that waits for the person's yes, because it takes gates away. */
  asking: Asking | null;
}

export interface Asking {
  lost: LostGates;
  /** What the step does, for the button that goes on. */
  action: "Apply" | "Take off" | "Delete";
  go: () => Promise<void>;
}

const UNSTAINED_WORDS = ["unstain", "cells only", "blank", "no stain", "unlabel"];

/** The use a sample's name suggests. */
export function guessUse(name: string): ControlUse {
  const low = name.toLowerCase();
  return UNSTAINED_WORDS.some((word) => low.includes(word)) ? "unstained" : "stain";
}

/** The lowest colour no other control has, or -1 when all are taken. */
export function freeTint(controls: readonly ControlDraft[]): number {
  for (let tint = 0; tint < TINTS; tint++) {
    if (!controls.some((control) => control.tint === tint)) return tint;
  }
  return -1;
}

/** The controls with `ids` added in order, each once, with a guessed use. */
export function withControls(
  controls: readonly ControlDraft[],
  ids: readonly number[],
  samples: readonly SampleRow[],
): ControlDraft[] {
  const next = [...controls];
  for (const id of ids) {
    const sample = samples.find((row) => row.id === id);
    if (sample === undefined || next.some((control) => control.sample === id)) continue;
    const use = guessUse(sample.name);
    // An unstained control has no line of its own colour, so it takes none.
    next.push({ sample: id, use, stain: "", detector: null, tint: use === "unstained" ? -1 : freeTint(next) });
  }
  return next;
}

/**
 * The controls after FlowGo proposed some: those the person picked stay as they are, those of an earlier
 * proposal go, and the new ones follow.
 */
export function withProposed(
  controls: readonly ControlDraft[],
  proposed: readonly Proposed[],
  cells = false,
): ControlDraft[] {
  const next = controls.filter((control) => control.why === undefined);
  for (const control of proposed) {
    if (next.some((known) => known.sample === control.sample)) continue;
    next.push({
      sample: control.sample,
      use: control.use,
      stain: control.stain ?? "",
      detector: control.detector ?? null,
      tint: control.use === "unstained" ? -1 : freeTint(next),
      why: control.why,
      ...(cells && control.stain != null ? { color: control.stain } : {}),
    });
  }
  return next;
}

/** The controls of the same color as `control` that have another stain name than it. */
export function otherwiseNamed(controls: readonly ControlDraft[], control: ControlDraft): ControlDraft[] {
  if (control.color === undefined || control.use !== "stain" || control.stain.trim() === "") return [];
  return controls.filter((row) => row.use === "stain" && row.color === control.color && row.stain !== control.stain);
}

/** The controls that are wells of `ids`, as the entries of a control map, and how many are not. */
export function mapEntries(
  controls: readonly ControlDraft[],
  samples: readonly SampleRow[],
  ids: ReadonlySet<number>,
): { entries: MapEntry[]; kept: number[]; left: number } {
  const entries: MapEntry[] = [];
  const kept: number[] = [];
  for (const spec of specs(controls)) {
    const well = samples.find((row) => row.id === spec.sample)?.well?.trim() ?? "";
    if (well === "" || !ids.has(spec.sample)) continue;
    const { sample, ...rest } = spec;
    entries.push({ well, ...rest });
    kept.push(sample);
  }
  return { entries, kept, left: controls.length - kept.length };
}

/** The controls in the form the engine takes. */
export function specs(controls: readonly ControlDraft[]): ControlSpec[] {
  return controls.map((control) => {
    const spec: ControlSpec = { sample: control.sample, use: control.use };
    if (control.use !== "unstained") {
      const stain = control.stain.trim();
      if (stain !== "") spec.stain = stain;
      if (control.detector !== null) spec.detector = control.detector;
    }
    return spec;
  });
}

/** Why the matrix cannot be looked for yet, or null when it can. */
export function notReady(controls: readonly ControlDraft[]): string | null {
  if (controls.length === 0) return "Add the control samples first.";
  if (!controls.some((control) => control.use !== "unstained")) {
    return "Add a control that carries a stain: an unstained control alone gives no matrix.";
  }
  return null;
}

/** The default name of a matrix that no stored one has yet, with the plate or group it is for. */
export function freshName(method: CompMethod, saved: readonly MatrixRow[], place = ""): string {
  const base = `${method === "spectral" ? "Unmixing" : "Compensation"} ${place}`.trim();
  const taken = new Set(saved.map((row) => row.name));
  if (!taken.has(base)) return base;
  for (let n = 2; ; n++) {
    if (!taken.has(`${base} ${n}`)) return `${base} ${n}`;
  }
}

function plural(count: number, one: string, many: string): string {
  return `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;
}

const START: CompState = {
  open: false,
  controls: [],
  channels: null,
  method: "compensation",
  methodPicked: false,
  autofluorescence: true,
  preview: null,
  stale: false,
  name: "",
  target: "all",
  scope: "all",
  source: "",
  maps: [],
  notes: [],
  taken: [],
  unread: [],
  answers: {},
  rejected: [],
  working: null,
  saved: [],
  viewing: null,
  storedAs: null,
  asking: null,
};

export class CompStore {
  private state: CompState = START;
  private listeners = new Set<() => void>();
  /** Counts the questions about detectors, so a late answer is dropped. */
  private asked = 0;
  /** Counts the proposals asked for, so a late answer is dropped. */
  private proposing = 0;

  constructor(readonly main: Store) {}

  get = (): CompState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<CompState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  private fail(error: unknown): void {
    this.main.toast("error", errorMessage(error));
  }

  // ---- the screen ----

  /**
   * Opens the screen. Several samples selected in the list become the controls when there are none yet. One
   * selected sample is only the one the plot shows, so it is not taken for a control.
   */
  show = (): void => {
    const { samples, selected } = this.main.get();
    let controls = this.state.controls.filter((control) => samples.some((row) => row.id === control.sample));
    if (controls.length === 0 && selected.size >= 2 && selected.size <= 64) {
      controls = withControls([], samples.filter((row) => selected.has(row.id)).map((row) => row.id), samples);
    }
    this.set({ open: true, controls });
    void this.loadChannels();
    void this.loadSaved();
    void this.loadMaps();
    void this.offerPlateMap();
  };

  /** Fills an empty list from the plate map, when there is one that says what the wells were stained with. */
  private offerPlateMap = async (): Promise<void> => {
    const { controls, source, working } = this.state;
    if (controls.length > 0 || working !== null || (source !== "" && source !== PLATE_MAP)) return;
    const labelled = this.main.get().samples.some((row) => Object.keys(row.labels ?? {}).length > 0);
    if (!labelled) return;
    const asked = this.proposing + 1;
    await this.takeControls(PLATE_MAP);
    // The person has picked another plate or source since: its own answer counts.
    if (asked !== this.proposing) return;
    const now = this.state;
    // A map about other things is no reason to say anything before the person asks.
    if (now.source === PLATE_MAP && now.controls.length === 0 && now.unread.length === 0) {
      this.set({ source: "", notes: [] });
    }
  };

  hide = (): void => this.set({ open: false });

  /** Forgets everything, for a workspace that was closed or changed for another. */
  reset = (): void => {
    this.proposing++;
    this.set({ ...START });
  };

  /**
   * Follows the workspace after a step taken anywhere: controls whose sample is gone are dropped, and the
   * stored matrices are read again.
   */
  workspaceChanged = (): void => {
    const { samples } = this.main.get();
    const controls = this.state.controls.filter((control) => samples.some((row) => row.id === control.sample));
    if (controls.length !== this.state.controls.length) this.set({ controls, stale: this.state.preview !== null });
    void this.loadSaved();
  };

  // ---- the controls ----

  private edited(patch: Partial<CompState>): void {
    this.set({ ...patch, stale: this.state.preview !== null });
  }

  addControls = (ids: readonly number[]): void => {
    const before = this.state.controls.length;
    this.edited({ controls: withControls(this.state.controls, ids, this.main.get().samples) });
    if (before === 0) void this.loadChannels();
  };

  removeControl = (sample: number): void => {
    const first = this.state.controls[0]?.sample;
    const { source, rejected } = this.state;
    this.edited({
      controls: this.state.controls.filter((control) => control.sample !== sample),
      ...(source === PLATE_MAP ? { rejected: [...rejected, sample] } : {}),
    });
    if (first === sample) void this.loadChannels();
  };

  clearControls = (): void => {
    // A proposal that is on its way would fill the list again.
    this.proposing++;
    if (this.state.working === "propose") this.set({ working: null });
    this.set({ controls: [], preview: null, stale: false, channels: null, storedAs: null, source: "", notes: [], asking: null });
    this.set({ taken: [], unread: [], rejected: [] });
  };

  private change(sample: number, patch: Partial<ControlDraft>): void {
    const controls = this.state.controls.map((control) => {
      if (control.sample !== sample) return control;
      const next = { ...control, ...patch };
      // A stain keeps a colour of its own and an unstained control gives it back.
      if (next.use === "unstained") next.tint = -1;
      else if (control.use === "unstained") next.tint = freeTint(this.state.controls);
      return next;
    });
    this.edited({ controls });
  }

  setUse = (sample: number, use: ControlUse): void => this.change(sample, { use });
  setStain = (sample: number, stain: string): void => this.change(sample, { stain });
  /** Gives every control of this one's color its stain name. */
  nameColor = (control: ControlDraft): void => {
    const others = new Set(otherwiseNamed(this.state.controls, control));
    this.edited({ controls: this.state.controls.map((row) => (others.has(row) ? { ...row, stain: control.stain } : row)) });
  };
  setDetector = (sample: number, detector: string | null): void => this.change(sample, { detector });

  setMethod = (method: CompMethod): void => this.edited({ method, methodPicked: true });
  setAutofluorescence = (on: boolean): void => this.edited({ autofluorescence: on });
  setName = (name: string): void => this.set({ name });
  setTarget = (target: Target): void => this.set({ target });

  // ---- a plate in one step ----

  /** The sets of samples on offer: all, each plate and each group. */
  sources(): PlateSource[] {
    return plateSources(this.main.get().samples, groupStore(this.main).get().groups);
  }

  /** The samples of a target. A plate or group that is gone reads as all samples, as the lists show it. */
  private samplesOf(target: Target): number[] {
    const { samples, selected } = this.main.get();
    if (target === "none") return [];
    if (target === "selected") return samples.filter((row) => selected.has(row.id)).map((row) => row.id);
    const sources = this.sources();
    return (sources.find((row) => row.key === target) ?? sources[0])?.samples ?? [];
  }

  /** The samples being unmixed. */
  scoped = (): number[] => this.samplesOf(this.state.scope);

  /** The plate or group being unmixed, for the matrix's name. */
  private place(): string {
    const label = this.sources().find((row) => row.key === this.state.scope && row.key !== "all")?.label ?? "";
    return label.replace(/^(Plate|Group) /, "");
  }

  /** Picks the samples to unmix. Controls that came from a map or the names are looked up again among them. */
  setScope = async (scope: Target): Promise<void> => {
    this.set({ scope, target: scope });
    if (this.state.source !== "") await this.takeControls(this.state.source);
  };

  /**
   * Takes the controls a control map, the plate map or the samples' names give for the samples being unmixed, in
   * place of those of an earlier proposal. Reads no events, unless it is the cells that are asked, and stores nothing.
   */
  takeControls = async (source: ControlSource): Promise<void> => {
    if (this.state.working !== null && this.state.working !== "propose") return;
    const asked = ++this.proposing;
    if (source !== this.state.source) this.set({ rejected: [] });
    if (source === "") {
      this.set({ source, notes: [], taken: [], unread: [], working: null });
      return;
    }
    this.set({ source, working: "propose" });
    let proposed: Proposed[] = [];
    let unread: AskedStain[] = [];
    let notes: string[];
    try {
      const reply = await this.main.host.call<Proposal>("comp.propose", {
        samples: this.scoped(),
        ...(fromCells(source)
          ? { cells: true, ...(source === "cells-all" ? { beside: this.samplesOf("all") } : {}) }
          : source === "names"
            ? { by: "names" }
            : source === PLATE_MAP
              ? { by: "plate_map", stains: this.state.answers }
              : { map: source.slice(mapSource("").length) }),
      });
      const { rejected } = this.state;
      proposed = reply.controls.filter((control) => !rejected.includes(control.sample));
      unread = reply.asked;
      notes = reply.notes;
    } catch (error) {
      // Said beside the lists, because another choice there is what puts it right.
      notes = [errorMessage(error)];
    }
    if (asked !== this.proposing) return;
    this.edited({ controls: withProposed(this.state.controls, proposed, fromCells(source)), notes, working: null });
    this.set({ taken: source === PLATE_MAP ? takenFromMap(proposed) : [], unread });
    await this.loadChannels();
  };

  /** Says what a text of the plate map means, or takes the answer back with null, and asks the map again. */
  answerStain = async (text: string, meaning: string | null): Promise<void> => {
    const { [text]: _, ...answers } = this.state.answers;
    this.set({ answers: meaning === null ? answers : { ...answers, [text]: meaning } });
    await this.takeControls(PLATE_MAP);
  };

  /**
   * Unmixes the plate in one step: builds the matrix from the controls listed, stores it and gives it to the
   * samples, as one step of undo. With no control listed it first takes those the samples' names give. What the
   * cells or the plate map give is only listed: the person has to look at it before it is used.
   */
  unmix = async (): Promise<void> => {
    if (this.state.working !== null || this.scoped().length === 0) return;
    const { source } = this.state;
    if (this.state.controls.length === 0 && (fromCells(source) || source === PLATE_MAP)) return this.takeControls(source);
    if (this.state.controls.length === 0) await this.takeControls(this.state.source === "" ? "names" : this.state.source);
    else if (this.state.channels === null) await this.loadChannels();
    // What is missing is said beside the lists and the button.
    if (this.state.working !== null || notReady(this.state.controls) !== null) return;
    const { controls, channels, methodPicked, method, autofluorescence, saved } = this.state;
    const samples = this.scoped();
    this.set({ working: "unmix" });
    try {
      const reply = await this.main.host.call<UnmixReply>("comp.unmix", {
        samples,
        hold: true,
        controls: specs(controls),
        // Without the detectors the engine picks the method that suits the instrument.
        ...(methodPicked || channels !== null ? { method, name: freshName(method, saved, this.place()) } : {}),
        ...(autofluorescence ? {} : { autofluorescence: false }),
      });
      const { preview, report } = reply;
      await this.main.adopt(report.state);
      const now = this.state;
      const { held } = report;
      this.set({
        preview,
        method: preview.method,
        stale: now.controls !== controls || now.method !== method || now.autofluorescence !== autofluorescence,
        viewing: null,
        storedAs: report.matrix,
        name: preview.matrix?.name ?? "",
      });
      if (held !== undefined && preview.matrix !== null) {
        // Nothing was stored. The matrix is there already, so a yes does not build it again.
        const matrix = preview.matrix;
        const setup = {
          controls: specs(controls),
          autofluorescence: preview.method === "spectral" && autofluorescence,
          ...(preview.quality == null ? {} : { quality: preview.quality }),
        };
        this.set({ asking: { lost: held, action: "Apply", go: () => this.store({ matrix, samples, setup }) } });
        return;
      }
      this.tell(report, `Applied the matrix ${preview.matrix?.name ?? ""} to ${plural(report.assigned.length, "sample", "samples")}.`);
      await this.loadSaved();
    } catch (error) {
      this.fail(error);
    } finally {
      this.set({ working: null });
      void this.main.refreshMemory();
    }
  };

  private loadMaps = async (): Promise<void> => {
    try {
      this.set({ maps: await this.main.host.call<ControlMap[]>("comp.maps") });
    } catch (error) {
      this.fail(error);
    }
  };

  /** Keeps the listed controls that are wells of the plate as a control map. One of the same name is replaced. */
  saveMap = async (name: string): Promise<boolean> => {
    const { controls } = this.state;
    const { entries, kept } = mapEntries(controls, this.main.get().samples, new Set(this.scoped()));
    const title = name.trim();
    try {
      const maps = await this.main.host.call<ControlMap[]>("comp.map_save", { name: title, entries });
      const wells = new Set(kept);
      this.set({
        maps,
        source: mapSource(title),
        // They are the map's now, so on the next plate that plate's own wells take their place.
        controls: this.state.controls.map((control) =>
          wells.has(control.sample) ? { ...control, why: control.why ?? `Kept in the control map ${title}.` } : control,
        ),
      });
      this.main.toast("info", `Kept the control map ${title} with ${plural(entries.length, "well", "wells")}.`);
      return true;
    } catch (error) {
      this.fail(error);
      return false;
    }
  };

  /** Deletes a control map. The controls it gave stay in the list. */
  removeMap = async (name: string): Promise<void> => {
    try {
      const maps = await this.main.host.call<ControlMap[]>("comp.map_remove", { name });
      this.set({ maps, ...(this.state.source === mapSource(name) ? { source: "", notes: [] } : {}) });
      this.main.toast("info", `Deleted the control map ${name}.`);
    } catch (error) {
      this.fail(error);
    }
  };

  /** Asks which detectors the controls have, and takes the instrument's method unless one was picked. */
  private async loadChannels(): Promise<void> {
    const asked = ++this.asked;
    const samples = this.state.controls.map((control) => control.sample);
    if (samples.length === 0) {
      this.set({ channels: null });
      return;
    }
    try {
      const channels = await this.main.host.call<ChannelReply>("comp.channels", { samples });
      if (asked !== this.asked) return;
      this.set({ channels, method: this.state.methodPicked ? this.state.method : channels.method });
    } catch {
      // The run says what is wrong with the file; the detectors are only a help.
      if (asked === this.asked) this.set({ channels: null });
    }
  }

  // ---- the matrix ----

  /** Builds the matrix from the controls and shows it. Nothing is stored. */
  run = async (): Promise<void> => {
    if (this.state.working !== null || notReady(this.state.controls) !== null) return;
    this.set({ working: "run" });
    try {
      const { method, autofluorescence, saved } = this.state;
      const preview = await this.main.host.call<CompPreview>("comp.run", {
        controls: specs(this.state.controls),
        method,
        autofluorescence: method === "spectral" && autofluorescence,
        name: freshName(method, saved, this.place()),
        // Looked at for light that the matrix does not explain.
        samples: this.scoped(),
      });
      this.set({ preview, stale: false, viewing: null, storedAs: null, name: preview.matrix?.name ?? "" });
    } catch (error) {
      this.fail(error);
    } finally {
      this.set({ working: null });
      void this.main.refreshMemory();
    }
  };

  /** The samples the matrix would be given to. */
  targets(): number[] {
    return this.samplesOf(this.state.target);
  }

  /** Tells what a step did, with the samples it left out. */
  private tell(report: CompReport, text: string): void {
    const detail = report.left_out.map((left) => `${left.name ?? `Sample ${left.sample}`}: ${left.reason}`);
    const left = detail.length === 0 ? "" : ` ${plural(detail.length, "sample was", "samples were")} left out.`;
    this.main.toast("info", text + left, detail);
  }

  /** Goes on with the step that would take gates away. */
  goOn = async (): Promise<void> => {
    const { asking } = this.state;
    if (asking === null) return;
    this.set({ asking: null });
    await asking.go();
  };

  /** Leaves the step undone. Nothing was stored. */
  leave = (): void => this.set({ asking: null });

  /**
   * Runs one command that changes the workspace, and tells what it did. One that would take gates away is held
   * back: `ask` is then what a yes does.
   */
  private async step(
    working: "apply" | "edit",
    command: string,
    args: Record<string, unknown>,
    told: (report: CompReport) => string,
    ask: Omit<Asking, "lost"> | null,
  ): Promise<CompReport | null> {
    if (this.state.working !== null) return null;
    this.set({ working });
    try {
      const report = await this.main.host.call<CompReport>(command, ask === null ? args : { ...args, hold: true });
      await this.main.adopt(report.state);
      if (report.held !== undefined && ask !== null) {
        this.set({ asking: { ...ask, lost: report.held } });
        return null;
      }
      if (report.done) this.tell(report, told(report));
      await this.loadSaved();
      return report;
    } catch (error) {
      this.fail(error);
      return null;
    } finally {
      this.set({ working: null });
    }
  }

  /** Stores the matrix that is shown and gives it to the chosen samples, as one step of undo. */
  apply = async (): Promise<void> => {
    const { preview, stale, name, method, autofluorescence, controls, storedAs } = this.state;
    if (preview?.matrix == null || stale || storedAs !== null) return;
    const matrix: MatrixSpec = { ...preview.matrix, name: name.trim() === "" ? preview.matrix.name : name.trim() };
    await this.store(
      {
        matrix,
        samples: this.targets(),
        setup: {
          controls: specs(controls),
          autofluorescence: method === "spectral" && autofluorescence,
          // The quality figures of the preview stay with the matrix.
          ...(preview.quality == null ? {} : { quality: preview.quality }),
        },
      },
      true,
    );
  };

  /** Stores a matrix and gives it to samples. With `ask`, a matrix that takes gates away waits for a yes. */
  private async store(args: { matrix: MatrixSpec; samples: number[]; setup: CompSetup }, ask = false): Promise<void> {
    const { name } = args.matrix;
    const report = await this.step(
      "apply",
      "comp.apply",
      { ...args },
      (done) =>
        done.assigned.length === 0
          ? `Saved the matrix ${name}.`
          : `Applied the matrix ${name} to ${plural(done.assigned.length, "sample", "samples")}.`,
      ask ? { action: "Apply", go: () => this.store(args) } : null,
    );
    if (report?.matrix != null) {
      this.set({ storedAs: report.matrix });
      await this.view(report.matrix);
    }
  }

  /** Gives a stored matrix to samples, or takes theirs away when `matrix` is null. */
  assign = (matrix: number | null, samples: readonly number[]): Promise<void> => this.give(matrix, samples, true);

  private async give(matrix: number | null, samples: readonly number[], ask: boolean): Promise<void> {
    const name = this.state.saved.find((row) => row.id === matrix)?.name ?? "";
    const report = await this.step(
      "edit",
      "comp.assign",
      { matrix, samples },
      (done) =>
        matrix === null
          ? `Took the matrix off ${plural(done.assigned.length, "sample", "samples")}.`
          : `Applied the matrix ${name} to ${plural(done.assigned.length, "sample", "samples")}.`,
      ask ? { action: matrix === null ? "Take off" : "Apply", go: () => this.give(matrix, samples, false) } : null,
    );
    if (report !== null && !report.done) {
      this.main.toast("info", matrix === null ? "None of these samples has a matrix." : "These samples have this matrix already.");
    }
    if (this.state.viewing !== null) await this.view(this.state.viewing.id);
  }

  /** Deletes a stored matrix. Undo brings it back with its samples. */
  remove = (id: number): Promise<void> => this.drop(id, true);

  private async drop(id: number, ask: boolean): Promise<void> {
    const name = this.state.saved.find((row) => row.id === id)?.name ?? "";
    const report = await this.step(
      "edit",
      "comp.remove",
      { id },
      () => `Deleted the matrix ${name}. Undo brings it back.`,
      ask ? { action: "Delete", go: () => this.drop(id, false) } : null,
    );
    if (report !== null && this.state.viewing?.id === id) this.set({ viewing: null });
  }

  /** Reads the stored matrices. A matrix being looked at that is gone, after an undo, is let go. */
  loadSaved = async (): Promise<void> => {
    if (!this.main.get().workspace.open) {
      this.set({ saved: [], viewing: null, storedAs: null });
      return;
    }
    try {
      const saved = await this.main.host.call<MatrixRow[]>("comp.list");
      const viewing = this.state.viewing;
      const row = viewing === null ? undefined : saved.find((entry) => entry.id === viewing.id);
      const { storedAs } = this.state;
      this.set({
        saved,
        viewing: viewing === null || row === undefined ? null : { ...viewing, samples: row.samples },
        // An undo that took the matrix away makes the preview free to apply again.
        storedAs: storedAs !== null && saved.some((entry) => entry.id === storedAs) ? storedAs : null,
      });
    } catch (error) {
      this.fail(error);
    }
  };

  /** Shows a stored matrix in place of the preview. */
  view = async (id: number): Promise<void> => {
    try {
      this.set({ viewing: await this.main.host.call<StoredMatrix>("comp.get", { id }) });
    } catch (error) {
      this.fail(error);
    }
  };

  /** Goes back from a stored matrix to the preview. */
  closeView = (): void => this.set({ viewing: null });

  /** Takes the controls a stored matrix was made from, to change them and build again. */
  restart = (stored: StoredMatrix): void => {
    if (stored.setup === null) return;
    const { samples } = this.main.get();
    let controls: ControlDraft[] = [];
    for (const spec of stored.setup.controls) {
      if (!samples.some((row) => row.id === spec.sample)) continue;
      controls.push({
        sample: spec.sample,
        use: spec.use,
        stain: spec.stain ?? "",
        detector: spec.detector ?? null,
        tint: spec.use === "unstained" ? -1 : freeTint(controls),
      });
    }
    this.set({
      controls,
      source: "",
      notes: [],
      method: stored.matrix.spectral ? "spectral" : "compensation",
      methodPicked: true,
      // A compensation matrix never had the choice, so it starts as a new screen does.
      autofluorescence: stored.matrix.spectral ? stored.setup.autofluorescence : true,
      preview: null,
      stale: false,
      viewing: null,
      storedAs: null,
    });
    void this.loadChannels();
  };
}

let current: CompStore | null = null;

/** The screen's store, made on first use from the main store. */
export function compStore(main: Store): CompStore {
  if (current === null || current.main !== main) current = new CompStore(main);
  return current;
}

export function useCompState(store: CompStore): CompState {
  return useSyncExternalStore(store.subscribe, store.get);
}
