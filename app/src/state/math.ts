// The math behind a derived number, as the engine's `math.*` commands
// answer it, and the window that shows it. Whatever the number is, the
// reply has the same shape, so there is one window for all of them.

import { useSyncExternalStore } from "react";
import { errorMessage } from "../engine/types";
import type { Store } from "./store";

/** The command that shows the math of one number. */
export interface MathRequest {
  command:
    | "math.stat"
    | "math.heatmap"
    | "math.table"
    | "math.condition"
    | "math.event"
    | "math.gate"
    | "math.far"
    | "math.qfacs"
    | "math.legendplex"
    | "math.cellcycle"
    | "math.proliferation"
    | "math.kinetics";
  args: Record<string, unknown>;
}

/** The math of one number (crates/flowgo-app/src/math.rs). Numbers are text, in full. */
export interface MathReply {
  title: string;
  place: string;
  formula: string;
  /** What went in; `open` shows the input's own math when it is derived too. */
  inputs: { name: string; value: string | null; open: MathRequest | null }[];
  /** Values side by side, such as those of every detector. The first cell names the row. */
  tables: {
    title: string;
    about: string;
    columns: string[];
    rows: { cells: string[]; open: MathRequest | null }[];
    totals: string[][];
  }[];
  steps: { what: string; math: string; result: string | null }[];
  result: string | null;
  notes: string[];
  /** The event the number is of. The same command with another `event` gives that one's math. */
  event: { number: number; of: number; previous: number | null; next: number | null } | null;
}

/** The math of the count of the population a platform window analyses. */
export function eventsMath(analysis: Record<string, unknown>): MathRequest {
  return { command: "math.stat", args: { sample: analysis.sample, population: analysis.population, stat: "count" } };
}

/** One number the window has gone to. */
export interface MathPage {
  request: MathRequest;
  /** The math, or that of the event before while another event's is worked out. */
  math: MathReply | null;
  failure: string | null;
  busy: boolean;
}

export interface MathState {
  /** The numbers opened, the one shown last. Empty while the window is closed. */
  pages: readonly MathPage[];
}

/** The math as text, tab-separated, for notes or a spreadsheet. */
export function mathText(math: MathReply): string {
  const lines = [math.title, math.place, `Formula\t${math.formula}`];
  if (math.inputs.length > 0) {
    lines.push("", "Inputs");
    for (const input of math.inputs) lines.push(`${input.name}\t${input.value ?? "empty"}`);
  }
  for (const table of math.tables) {
    lines.push("", table.title, table.about, table.columns.join("\t"));
    for (const row of table.rows) lines.push(row.cells.join("\t"));
    for (const total of table.totals) lines.push(total.join("\t"));
  }
  if (math.steps.length > 0) {
    lines.push("", "Steps");
    for (const step of math.steps) lines.push(`${step.what}\t${step.math}\t${step.result ?? "empty"}`.trimStart());
  }
  lines.push("", `Result\t${math.result ?? "no value"}`, ...math.notes);
  return `${lines.join("\n")}\n`;
}

export class MathStore {
  private state: MathState = { pages: [] };
  private listeners = new Set<() => void>();

  constructor(private readonly main: Store) {}

  get = (): MathState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(pages: readonly MathPage[]): void {
    this.state = { pages };
    for (const listener of this.listeners) listener();
  }

  /** Opens the window on a number. */
  show = (request: MathRequest): void => this.push([], request, null);

  /** Goes from the number shown to one of its inputs. */
  follow = (request: MathRequest): void => this.push(this.state.pages, request, null);

  /** Goes from the event shown to another one, in its place. */
  toEvent = (event: number): void => {
    const page = this.state.pages[this.state.pages.length - 1];
    if (page === undefined) return;
    const request: MathRequest = { ...page.request, args: { ...page.request.args, event } };
    this.push(this.state.pages.slice(0, -1), request, page.math);
  };

  back = (): void => this.set(this.state.pages.slice(0, -1));

  close = (): void => this.set([]);

  private push(before: readonly MathPage[], request: MathRequest, meanwhile: MathReply | null): void {
    const page: MathPage = { request, math: meanwhile, failure: null, busy: true };
    this.set([...before, page]);
    const fill = (patch: Partial<MathPage>) => {
      // The window may have moved on or closed while the engine worked.
      if (this.state.pages.some((other) => other.request === request)) {
        this.set(this.state.pages.map((other) => (other.request === request ? { ...other, ...patch } : other)));
      }
    };
    this.main.host.call<MathReply>(request.command, request.args).then(
      (math) => fill({ math, busy: false }),
      (error: unknown) => fill({ failure: errorMessage(error), busy: false }),
    );
  }
}

const stores = new WeakMap<Store, MathStore>();

export function mathStore(main: Store): MathStore {
  let store = stores.get(main);
  if (store === undefined) {
    store = new MathStore(main);
    stores.set(main, store);
  }
  return store;
}

export function useMathState(store: MathStore): MathState {
  return useSyncExternalStore(store.subscribe, store.get);
}
