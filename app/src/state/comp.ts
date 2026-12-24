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
  type ControlSpec,
  type ControlUse,
  errorMessage,
  type MatrixRow,
  type MatrixSpec,
  type SampleRow,
  type StoredMatrix,
} from "../engine/types";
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
}

/** Which samples get the matrix when it is applied. */
export type Target = "all" | "selected" | "none";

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
  /** What the engine is doing for this screen. */
  working: "run" | "apply" | "edit" | null;
  saved: MatrixRow[];
  /** A stored matrix that is being looked at, in place of the preview. */
  viewing: StoredMatrix | null;
  /** The stored matrix the preview was applied as, so that it is not stored twice. */
  storedAs: number | null;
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

/** The default name of a matrix that no stored one has yet. */
export function freshName(method: CompMethod, saved: readonly MatrixRow[]): string {
  const base = method === "spectral" ? "Unmixing" : "Compensation";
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
  working: null,
  saved: [],
  viewing: null,
  storedAs: null,
};

export class CompStore {
  private state: CompState = START;
  private listeners = new Set<() => void>();
  /** Counts the questions about detectors, so a late answer is dropped. */
  private asked = 0;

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
  };

  hide = (): void => this.set({ open: false });

  /** Forgets everything, for a workspace that was closed or changed for another. */
  reset = (): void => this.set({ ...START });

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
    this.edited({ controls: this.state.controls.filter((control) => control.sample !== sample) });
    if (first === sample) void this.loadChannels();
  };

  clearControls = (): void => {
    this.set({ controls: [], preview: null, stale: false, channels: null, storedAs: null });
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
  setDetector = (sample: number, detector: string | null): void => this.change(sample, { detector });

  setMethod = (method: CompMethod): void => this.edited({ method, methodPicked: true });
  setAutofluorescence = (on: boolean): void => this.edited({ autofluorescence: on });
  setName = (name: string): void => this.set({ name });
  setTarget = (target: Target): void => this.set({ target });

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
        name: freshName(method, saved),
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
    const { samples, selected } = this.main.get();
    if (this.state.target === "none") return [];
    if (this.state.target === "selected") return samples.filter((row) => selected.has(row.id)).map((row) => row.id);
    return samples.map((row) => row.id);
  }

  /** Runs one command that changes the workspace, and tells what it did. */
  private async step(
    working: "apply" | "edit",
    command: string,
    args: Record<string, unknown>,
    told: (report: CompReport) => string,
  ): Promise<CompReport | null> {
    if (this.state.working !== null) return null;
    this.set({ working });
    try {
      const report = await this.main.host.call<CompReport>(command, args);
      await this.main.adopt(report.state);
      if (report.done) {
        const detail = report.left_out.map((left) => `${left.name ?? `Sample ${left.sample}`}: ${left.reason}`);
        const left = detail.length === 0 ? "" : ` ${plural(detail.length, "sample was", "samples were")} left out.`;
        this.main.toast("info", told(report) + left, detail);
      }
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
    const report = await this.step(
      "apply",
      "comp.apply",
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
      (done) =>
        done.assigned.length === 0
          ? `Saved the matrix ${matrix.name}.`
          : `Applied the matrix ${matrix.name} to ${plural(done.assigned.length, "sample", "samples")}.`,
    );
    if (report?.matrix != null) {
      this.set({ storedAs: report.matrix });
      await this.view(report.matrix);
    }
  };

  /** Gives a stored matrix to samples, or takes theirs away when `matrix` is null. */
  assign = async (matrix: number | null, samples: readonly number[]): Promise<void> => {
    const name = this.state.saved.find((row) => row.id === matrix)?.name ?? "";
    const report = await this.step("edit", "comp.assign", { matrix, samples }, (done) =>
      matrix === null
        ? `Took the matrix off ${plural(done.assigned.length, "sample", "samples")}.`
        : `Applied the matrix ${name} to ${plural(done.assigned.length, "sample", "samples")}.`,
    );
    if (report !== null && !report.done) {
      this.main.toast("info", matrix === null ? "None of these samples has a matrix." : "These samples have this matrix already.");
    }
    if (this.state.viewing !== null) await this.view(this.state.viewing.id);
  };

  /** Deletes a stored matrix. Undo brings it back with its samples. */
  remove = async (id: number): Promise<void> => {
    const name = this.state.saved.find((row) => row.id === id)?.name ?? "";
    const report = await this.step("edit", "comp.remove", { id }, () => `Deleted the matrix ${name}. Undo brings it back.`);
    if (report !== null && this.state.viewing?.id === id) this.set({ viewing: null });
  };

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
