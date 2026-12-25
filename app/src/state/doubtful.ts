// The automatic gates worth a look, for the sample list: which samples have
// one, and the order to look at them, those first whose gate changes the
// results most. A store of its own, made from the main store. The marks and
// what each gate changes come from the engine
// (crates/flowgo-app/src/doubtful.rs).

import { useSyncExternalStore } from "react";
import { formatStat } from "../ui/statistics";
import type { Store } from "./store";

/** The median that moves most when a gate is left out and the others stay. */
export interface GateEffect {
  /** The population the median is of. */
  inside: string;
  events: number;
  stain: string;
  with: number;
  without: number;
  /** How far apart they are, in percent of the length of the stain's axis. */
  moves: number;
}

/** A row of `gates.doubtful`. */
export interface DoubtfulGate {
  sample: number;
  population: number;
  gate: string;
  reason: string;
  effect: GateEffect | null;
}

/** A row of `gates.live.notes`: what holds for the live gates of a whole cell line, in words. */
export interface LiveNote {
  note: string;
  samples: number[];
}

export interface DoubtfulState {
  /** Whether the sample list shows only these samples. */
  open: boolean;
  /** The marked gates of each sample, the one that changes most first. */
  gates: ReadonlyMap<number, DoubtfulGate[]>;
  /** Where each sample stands in the order to look in, once what the gates change is known. */
  order: ReadonlyMap<number, number>;
  /** What is said once of a cell line in place of a mark on each of its samples. */
  notes: readonly LiveNote[];
  /** Whether what the gates change is still being worked out. */
  working: boolean;
}

/** Medians of fewer events are shaky, and such gates come after the others (`FEW_EVENTS` in the engine). */
const FEW_EVENTS = 100;

const NONE: DoubtfulState = { open: false, gates: new Map(), order: new Map(), notes: [], working: false };

/** The engine's rows by sample. They come in the order to look in, which a sample has from its first gate. */
export function bySample(rows: readonly DoubtfulGate[]): Pick<DoubtfulState, "gates" | "order"> {
  const gates = new Map<number, DoubtfulGate[]>();
  for (const row of rows) {
    const held = gates.get(row.sample);
    if (held === undefined) gates.set(row.sample, [row]);
    else held.push(row);
  }
  return { gates, order: new Map([...gates.keys()].map((sample, at) => [sample, at])) };
}

/** The notes on these samples only, each with those of them it is about. */
export function notesOn(notes: readonly LiveNote[], samples: ReadonlySet<number>): LiveNote[] {
  return notes
    .map(({ note, samples: all }) => ({ note, samples: all.filter((id) => samples.has(id)) }))
    .filter((held) => held.samples.length > 0);
}

/** What a gate changes, in words, as the engine has it for the assistant (`GateEffect::sentence`). */
export function effectText({ stain, inside, events, with: kept, without }: GateEffect): string {
  const few = events >= FEW_EVENTS ? "" : events === 1 ? " Only 1 event is in it." : ` Only ${events} events are in it.`;
  return `Median of ${stain} in ${inside}: ${formatStat(kept)} with this gate, ${formatStat(without)} without it.${few}`;
}

/** The same for the line under a sample's name. */
export function effectLine({ gate, effect }: DoubtfulGate): string {
  if (effect === null) return gate;
  return `${gate} · ${effect.stain} ${formatStat(effect.with)}, without it ${formatStat(effect.without)}`;
}

/** How far the median moves, for a narrow column. */
export function movesText(moves: number): string {
  return moves < 0.05 ? "0%" : `${moves.toFixed(1)}%`;
}

export class DoubtfulStore {
  private state: DoubtfulState = NONE;
  private listeners = new Set<() => void>();
  /** The workspace and revision the marks are of, and a count so a late answer is dropped. */
  private path: string | null = null;
  private revision = -1;
  private asked = 0;

  constructor(readonly main: Store) {
    main.subscribe(() => this.sync());
    this.sync();
  }

  get = (): DoubtfulState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  /** Narrows the sample list to the marked samples, or shows all again. */
  show = (open: boolean): void => {
    this.set({ ...this.state, open });
    if (open) void this.load();
  };

  private set(state: DoubtfulState): void {
    this.state = state;
    for (const listener of this.listeners) listener();
  }

  private sync(): void {
    const { workspace } = this.main.get();
    const { path, revision } = workspace;
    if (path === this.path && revision === this.revision) return;
    const other = path !== this.path;
    this.path = path;
    this.revision = revision;
    this.asked++;
    if (other) this.set(NONE);
    if (workspace.open) void this.load();
  }

  /** Reads the marks, and what the gates change only while the list shows it: that takes events. */
  private async load(): Promise<void> {
    const asked = ++this.asked;
    const effects = this.state.open;
    if (effects) this.set({ ...this.state, working: true });
    const [rows, notes] = await Promise.all([
      this.main.host.call<DoubtfulGate[]>("gates.doubtful", { effects }).catch(() => []),
      this.main.host.call<LiveNote[]>("gates.live.notes").catch(() => []),
    ]);
    if (asked !== this.asked) return;
    this.set({ ...this.state, ...bySample(rows), notes, working: false });
  }
}

let current: DoubtfulStore | null = null;

/** The store of the marked gates, made on first use from the main store. */
export function doubtfulStore(main: Store): DoubtfulStore {
  if (current === null || current.main !== main) current = new DoubtfulStore(main);
  return current;
}

export function useDoubtful(main: Store): DoubtfulState {
  const store = doubtfulStore(main);
  return useSyncExternalStore(store.subscribe, store.get);
}
