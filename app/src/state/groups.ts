// Sample groups: the list the engine keeps, and which group the sample
// list is narrowed to. A store of its own, made from the main store.

import { useSyncExternalStore } from "react";
import type { GateReport, WorkspaceState } from "../engine/types";
import type { Store } from "./store";

export type Connector = "and" | "or";
export type Test = "contains" | "does_not_contain" | "equals" | "does_not_equal" | "starts_with" | "ends_with";

/** One rule of a group: a keyword, a comparison and a text. */
export interface Criterion {
  connector?: Connector;
  keyword: string;
  test: Test;
  value: string;
}

export interface GroupRow {
  id: number;
  name: string;
  /** Takes the samples that fit its rules, also ones added later. */
  live: boolean;
  synchronized: boolean;
  colour: string | null;
  criteria: Criterion[];
  /** The samples in it, in the order of the sample list. */
  members: number[];
  /** How many gates the group itself holds. */
  gates: number;
}

export interface KeywordRow {
  keyword: string;
  /** How many different values the samples have for it. */
  values: number;
}

interface GroupReport {
  done: boolean;
  label: string | null;
  ids: number[];
  state: WorkspaceState;
}

export interface GroupState {
  groups: GroupRow[];
  /** The group the sample list shows. Null is all samples. */
  active: number | null;
}

export const TESTS: { test: Test; label: string }[] = [
  { test: "contains", label: "contains" },
  { test: "does_not_contain", label: "does not contain" },
  { test: "equals", label: "is" },
  { test: "does_not_equal", label: "is not" },
  { test: "starts_with", label: "starts with" },
  { test: "ends_with", label: "ends with" },
];

/** A group's rules in words, such as `NAME contains comp`. */
export function describeRules(criteria: readonly Criterion[]): string {
  return criteria
    .map((rule, index) => {
      const test = TESTS.find((entry) => entry.test === rule.test)?.label ?? rule.test;
      const text = `${rule.keyword} ${test} ${rule.value}`;
      return index === 0 ? text : `${rule.connector === "or" ? "or" : "and"} ${text}`;
    })
    .join(" ");
}

const plural = (count: number) => (count === 1 ? "1 sample" : `${count.toLocaleString("en-US")} samples`);

export class GroupStore {
  private state: GroupState = { groups: [], active: null };
  private listeners = new Set<() => void>();
  /** The workspace the list was read from, as path and revision. */
  private loaded = "";
  /** Counts the lists asked for, so a late answer is dropped. */
  private asked = 0;

  constructor(readonly main: Store) {
    main.subscribe(() => this.sync());
    this.sync();
  }

  get = (): GroupState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<GroupState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Reads the groups again when the workspace has changed. */
  private sync(): void {
    const { workspace } = this.main.get();
    const key = workspace.open ? `${workspace.path}|${workspace.revision}` : "";
    if (key === this.loaded) return;
    const sameFile = key.split("|")[0] === this.loaded.split("|")[0];
    this.loaded = key;
    if (!workspace.open) {
      this.set({ groups: [], active: null });
      return;
    }
    if (!sameFile) this.set({ groups: [], active: null });
    const asked = ++this.asked;
    void this.main.host
      .call<GroupRow[]>("groups.list")
      .then((groups) => {
        if (asked !== this.asked) return;
        const active = groups.some((group) => group.id === this.state.active) ? this.state.active : null;
        this.set({ groups, active });
      })
      .catch(() => {});
  }

  /** Narrows the sample list to a group. Null shows all samples. */
  show(id: number | null): void {
    this.set({ active: id });
  }

  /** The keywords a rule can name. */
  keywords(): Promise<KeywordRow[]> {
    return this.main.host.call<KeywordRow[]>("groups.keywords").catch(() => []);
  }

  /** Makes a group. Resolves to whether it was made. */
  async create(name: string, criteria: Criterion[], live: boolean, samples: number[]): Promise<boolean> {
    const report = await this.main.command<GroupReport>("groups.create", { name, criteria, live, samples });
    const id = report?.ids[0];
    if (id === undefined) return false;
    this.set({ active: id });
    return true;
  }

  /** Makes one group for each value the samples have for a keyword. */
  async byKeyword(keyword: string): Promise<boolean> {
    const report = await this.main.command<GroupReport>("groups.by_keyword", { keyword });
    if (report === null) return false;
    const made = report.ids.length;
    this.main.toast("info", made === 0 ? `Every value of ${keyword} already has a group.` : `Made ${made === 1 ? "1 group" : `${made} groups`} from ${keyword}.`);
    return true;
  }

  async rename(id: number, name: string): Promise<boolean> {
    return (await this.main.command<GroupReport>("groups.update", { group: id, name })) !== null;
  }

  /** Turns Synchronize Gates on or off for a group. */
  async synchronize(group: GroupRow, on: boolean): Promise<void> {
    const report = await this.main.command<GroupReport>("groups.update", { group: group.id, synchronized: on });
    if (report !== null) {
      this.main.toast("info", on ? `Gates of ${group.name} are synchronized: a gate changed on one member now changes on all.` : `Gates of ${group.name} are no longer synchronized.`);
    }
  }

  async remove(id: number): Promise<void> {
    await this.main.command<GroupReport>("groups.remove", { group: id });
  }

  /** Puts the selected samples into a group. */
  async addSelected(group: GroupRow): Promise<void> {
    const samples = [...this.main.get().selected];
    const report = await this.main.command<GroupReport>("groups.add_samples", { group: group.id, samples });
    if (report !== null) {
      this.main.toast("info", report.done ? `Added ${plural(samples.length)} to ${group.name}.` : `They are already in ${group.name}.`);
    }
  }

  /** Takes the selected samples out of a group. They stay in the workspace. */
  async removeSelected(group: GroupRow): Promise<void> {
    const samples = [...this.main.get().selected];
    await this.main.command<GroupReport>("groups.remove_samples", { group: group.id, samples });
  }

  /** Makes the gates of the sample in focus the group's, on every member. */
  async applyFocus(group: GroupRow): Promise<void> {
    const { focus } = this.main.get();
    if (focus === null) return;
    const report = await this.main.command<GateReport>("groups.apply", { group: group.id, from: focus });
    if (report?.done) this.main.toast("info", `Applied these gates to ${group.name} (${plural(group.members.length)}).`);
  }
}

let current: GroupStore | null = null;

/** The groups' store, made on first use from the main store. */
export function groupStore(main: Store): GroupStore {
  if (current === null || current.main !== main) current = new GroupStore(main);
  return current;
}

export function useGroupState(store: GroupStore): GroupState {
  return useSyncExternalStore(store.subscribe, store.get);
}
