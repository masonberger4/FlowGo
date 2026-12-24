// The math behind a derived number, as the engine's `math.*` commands
// answer it, and the window that shows it. Whatever the number is, the
// reply has the same shape, so there is one window for all of them.

import { useSyncExternalStore } from "react";
import { errorMessage } from "../engine/types";
import type { Store } from "./store";

/** The command that shows the math of one number. */
export interface MathRequest {
  command: "math.stat" | "math.table";
  args: Record<string, unknown>;
}

/** The math of one number (crates/flowgo-app/src/math.rs). Numbers are text, in full. */
export interface MathReply {
  title: string;
  place: string;
  formula: string;
  /** What went in; `open` shows the input's own math when it is derived too. */
  inputs: { name: string; value: string | null; open: MathRequest | null }[];
  steps: { what: string; math: string; result: string | null }[];
  result: string | null;
  notes: string[];
}

/** One number the window has gone to. */
export interface MathPage {
  request: MathRequest;
  math: MathReply | null;
  failure: string | null;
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
  show = (request: MathRequest): void => this.push([], request);

  /** Goes from the number shown to one of its inputs. */
  follow = (request: MathRequest): void => this.push(this.state.pages, request);

  back = (): void => this.set(this.state.pages.slice(0, -1));

  close = (): void => this.set([]);

  private push(before: readonly MathPage[], request: MathRequest): void {
    const page: MathPage = { request, math: null, failure: null };
    this.set([...before, page]);
    const fill = (patch: Partial<MathPage>) => {
      // The window may have moved on or closed while the engine worked.
      if (this.state.pages.some((other) => other.request === request)) {
        this.set(this.state.pages.map((other) => (other.request === request ? { ...other, ...patch } : other)));
      }
    };
    this.main.host.call<MathReply>(request.command, request.args).then(
      (math) => fill({ math }),
      (error: unknown) => fill({ failure: errorMessage(error) }),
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
