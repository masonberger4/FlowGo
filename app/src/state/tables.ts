// The table editor: the workspace's tables, the one being edited, its
// preview over a group, and export to Excel or CSV. A store of its own,
// made from the main store, like the keyword editor's.
//
// Every change to a table is sent whole with `tables.update`, so it is one
// step of undo (crates/flowgo-app/src/tables.rs).

import { useSyncExternalStore } from "react";
import type { PopulationRow, ScaleRow, TreeReply, WorkspaceState } from "../engine/types";
import type { Conditions, Place } from "./conditions";
import { stainedMarkers } from "./markers";
import type { CellMark } from "./offScale";
import type { Store } from "./store";

/** What a column shows: a statistic of a population, a keyword, or a FlowJo formula over other columns. */
export type ColumnSpec =
  | {
      kind: "statistic";
      /** The population's names from the top of the tree; empty for all events. */
      path: string[];
      stat: string;
      parameter?: string;
      percentile?: number;
      /** The ancestor's name, for `freq_of`. */
      of?: string;
    }
  | { kind: "keyword"; name: string }
  | { kind: "formula"; formula: string };

export type ColumnRecord = ColumnSpec & { rename?: string; hidden?: boolean };

export interface TableRecord {
  v?: number;
  name: string;
  columns: ColumnRecord[];
  /** How the samples are put together, for one row per condition. */
  conditions?: Conditions;
}

/** One row of `tables.list`. */
export interface TableRow extends TableRecord {
  id: number;
  /** Each column's header as FlowJo would write it, hidden ones included. */
  headers: string[];
}

/** The reply of `gates.auto.positive`, as far as it is shown. */
export interface PositiveReport {
  done: boolean;
  state: WorkspaceState;
  gated: number;
  added: number;
  moved: number;
  columns: number;
  notes: string[];
}

/** What percent positive did, in words. */
export function positiveOutcome(report: PositiveReport): { text: string; notes: string[] } {
  const { gated, added, moved, notes } = report;
  if (gated === 0) return { text: "No sample got a gate for its positive cells.", notes };
  const samples = gated === 1 ? "1 sample" : `${gated.toLocaleString("en-US")} samples`;
  if (!report.done) return { text: `The gates for positive cells of ${samples} are where they belong already.`, notes };
  const what = added > 0 || moved === 0 ? "Gated the" : "Moved the gates for";
  return { text: `${what} positive cells of ${samples}. The table shows their percentage beside each stain.`, notes };
}

interface TableReport {
  done: boolean;
  label: string | null;
  ids: number[];
  tables: TableRow[];
  state: WorkspaceState;
}

export interface PreviewRow {
  sample: number | null;
  label: string;
  cells: string[];
  /** What the row's wells hold, for a table by condition. */
  holds?: (string | null)[];
  /** The cells that rest on cells off the instrument's scale. */
  marks?: CellMark[];
}

export interface TablePreview {
  headers: string[];
  rows: PreviewRow[];
  samples: number;
  cut: boolean;
  problems: string[];
  /** What each header's column holds, for a table by condition. */
  places?: Place[];
  /** What the marks mean, when there are some. */
  off_scale?: string;
}

interface TableExported {
  path: string;
  rows: number;
  columns: number;
  problems: string[];
}

interface GroupChoice {
  id: number;
  name: string;
  members: number[];
}

/** A statistic a column can show. */
export interface TableStat {
  stat: string;
  label: string;
  parameter: boolean;
}

/** The statistics on offer, in the order of FlowJo's list. */
export const TABLE_STATS: readonly TableStat[] = [
  { stat: "count", label: "Count", parameter: false },
  { stat: "freq_parent", label: "Freq. of Parent", parameter: false },
  { stat: "freq_grandparent", label: "Freq. of Grandparent", parameter: false },
  { stat: "freq_total", label: "Freq. of Total", parameter: false },
  { stat: "freq_of", label: "Freq. of ancestor", parameter: false },
  { stat: "median", label: "Median", parameter: true },
  { stat: "mean", label: "Mean", parameter: true },
  { stat: "geometric_mean", label: "Geometric Mean", parameter: true },
  { stat: "mode", label: "Mode", parameter: true },
  { stat: "percentile", label: "Percentile", parameter: true },
  { stat: "sd", label: "SD", parameter: true },
  { stat: "cv", label: "CV", parameter: true },
  { stat: "robust_sd", label: "Robust SD", parameter: true },
  { stat: "robust_cv", label: "Robust CV", parameter: true },
  { stat: "mad", label: "Median Abs Dev", parameter: true },
  { stat: "mad_percent", label: "%rMAD", parameter: true },
];

export function tableStat(stat: string): TableStat {
  return TABLE_STATS.find((row) => row.stat === stat) ?? (TABLE_STATS[0] as TableStat);
}

/** Each population's names from the top of the tree, in the tree's order. */
export function populationPaths(populations: readonly PopulationRow[]): string[][] {
  const byId = new Map(populations.map((row) => [row.id, row]));
  const pathOf = (row: PopulationRow): string[] => {
    const names: string[] = [];
    let at: PopulationRow | undefined = row;
    let guard = 0;
    while (at !== undefined && guard++ < 1000) {
      names.unshift(at.name);
      at = at.parent === null ? undefined : byId.get(at.parent);
    }
    return names;
  };
  return populations.map(pathOf);
}

/** The tables on offer when there are none, each with one row per sample. */
export type StarterTable = "percent" | "counts" | "medians";

/** The columns a starter table begins with. None when the sample has nothing to put in it. */
export function starterColumns(
  kind: StarterTable,
  state: Pick<TablesState, "paths" | "picked" | "parameters">,
): ColumnRecord[] {
  if (kind === "medians") {
    return stainedMarkers(state.parameters).map((row) => ({
      kind: "statistic",
      path: state.picked,
      stat: "median",
      parameter: row.name,
    }));
  }
  const stat = kind === "percent" ? "freq_parent" : "count";
  // Without gates the count of all events still says something.
  const paths = kind === "counts" && state.paths.length === 0 ? [[]] : state.paths;
  return paths.map((path) => ({ kind: "statistic", path, stat }));
}

export interface TablesState {
  open: boolean;
  /** The tables and populations have been read since the editor was opened. */
  ready: boolean;
  tables: TableRow[];
  /** The table being edited. */
  current: number | null;
  groups: GroupChoice[];
  /** The group whose samples are the rows; null for every sample. */
  group: number | null;
  /** The populations to choose from, as paths of names. */
  paths: string[][];
  /** The population picked in the gating tree; empty for all events. */
  picked: string[];
  parameters: ScaleRow[];
  preview: TablePreview | null;
  loading: boolean;
  /** What makes up the table is shown; folded away, the table has the page. */
  settings: boolean;
  /** An export has the math of its numbers on a second sheet. */
  math: boolean;
}

const EMPTY: TablesState = {
  open: false,
  ready: false,
  tables: [],
  current: null,
  groups: [],
  group: null,
  paths: [],
  picked: [],
  parameters: [],
  preview: null,
  loading: false,
  settings: true,
  math: false,
};

/** Whether a table opens with its settings: not when its rows are conditions already. */
function unfolded(tables: readonly TableRow[], id: number | null): boolean {
  return tables.find((table) => table.id === id)?.conditions === undefined;
}

export class TablesStore {
  private state: TablesState = EMPTY;
  private listeners = new Set<() => void>();
  private asked = 0;

  constructor(private readonly main: Store) {}

  get = (): TablesState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<TablesState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  show = (): void => {
    this.set({ open: true, ready: false });
    void this.load();
  };

  hide = (): void => this.set({ open: false, preview: null });

  current(): TableRow | null {
    return this.state.tables.find((table) => table.id === this.state.current) ?? null;
  }

  /** Reads the tables, groups, populations and parameters again, then the preview. */
  async load(): Promise<void> {
    const { host } = this.main;
    const [tables, groups] = await Promise.all([
      host.call<TableRow[]>("tables.list").catch(() => [] as TableRow[]),
      host.call<GroupChoice[]>("groups.list").catch(() => [] as GroupChoice[]),
    ]);
    const current = tables.some((table) => table.id === this.state.current) ? this.state.current : (tables[0]?.id ?? null);
    const group = groups.some((row) => row.id === this.state.group) ? this.state.group : null;
    // Populations and parameters from the sample in focus, or else the first.
    const { focus, samples, picked: pickedId } = this.main.get();
    const sample = focus ?? samples[0]?.id ?? null;
    let paths: string[][] = [];
    let picked: string[] = [];
    let parameters: ScaleRow[] = [];
    if (sample !== null) {
      const tree = await host.call<TreeReply>("gates.tree", { sample }).catch(() => null);
      paths = tree ? populationPaths(tree.populations) : [];
      picked = paths[tree?.populations.findIndex((row) => row.id === pickedId) ?? -1] ?? [];
      parameters = await host.call<ScaleRow[]>("scales.list", { sample }).catch(() => [] as ScaleRow[]);
    }
    // Results by condition open as the table alone.
    const settings = this.state.ready ? this.state.settings : unfolded(tables, current);
    this.set({ ready: true, settings, tables, groups, current, group, paths, picked, parameters });
    await this.refresh();
  }

  /** Computes the preview of the table being edited. */
  async refresh(): Promise<void> {
    const { current, group } = this.state;
    const asked = ++this.asked;
    if (current === null) {
      this.set({ preview: null, loading: false });
      return;
    }
    this.set({ loading: true });
    try {
      const preview = await this.main.host.call<TablePreview>("tables.preview", { id: current, group });
      if (asked === this.asked) this.set({ preview });
    } catch {
      if (asked === this.asked) this.set({ preview: null });
    } finally {
      if (asked === this.asked) this.set({ loading: false });
    }
  }

  pick = (id: number): void => {
    this.set({ current: id, preview: null, settings: unfolded(this.state.tables, id) });
    void this.refresh();
  };

  pickGroup = (group: number | null): void => {
    this.set({ group });
    void this.refresh();
  };

  private async adopt(report: TableReport | null, pick?: number): Promise<void> {
    if (report === null) return;
    this.set({ tables: report.tables, current: pick ?? this.state.current });
    await this.refresh();
  }

  /** Makes a table, empty or with these columns, as one step of undo. */
  async create(start: { name?: string; columns?: ColumnRecord[] } = {}): Promise<void> {
    const report = await this.main.command<TableReport>("tables.create", start);
    if (report !== null) this.set({ settings: true });
    await this.adopt(report, report?.ids[0]);
  }

  async remove(): Promise<void> {
    const table = this.current();
    if (!table) return;
    const report = await this.main.command<TableReport>("tables.remove", { id: table.id });
    if (report !== null) this.set({ current: report.tables[0]?.id ?? null });
    await this.adopt(report, report?.tables[0]?.id);
  }

  /** Stores the table being edited with this change, as one step of undo. */
  async change(label: string, edit: (table: TableRecord) => TableRecord): Promise<void> {
    const table = this.current();
    if (!table) return;
    const { id, headers: _headers, ...record } = table;
    const report = await this.main.command<TableReport>("tables.update", { id, table: edit(record), label });
    await this.adopt(report);
  }

  rename = (name: string): Promise<void> => this.change("Rename table", (table) => ({ ...table, name }));

  addColumn = (column: ColumnRecord): Promise<void> =>
    this.change("Add column", (table) => ({ ...table, columns: [...table.columns, column] }));

  removeColumn = (at: number): Promise<void> =>
    this.change("Remove column", (table) => ({ ...table, columns: table.columns.filter((_, i) => i !== at) }));

  moveColumn = (at: number, by: -1 | 1): Promise<void> =>
    this.change("Move column", (table) => {
      const columns = [...table.columns];
      const to = at + by;
      if (to < 0 || to >= columns.length) return table;
      [columns[at], columns[to]] = [columns[to] as ColumnRecord, columns[at] as ColumnRecord];
      return { ...table, columns };
    });

  setColumn = (at: number, patch: Partial<Pick<ColumnRecord, "rename" | "hidden">>, label: string): Promise<void> =>
    this.change(label, (table) => ({
      ...table,
      columns: table.columns.map((column, i) => (i === at ? ({ ...column, ...patch } as ColumnRecord) : column)),
    }));

  /** Puts the samples together into conditions, or gives each its own row again. */
  setConditions = (conditions: Conditions | undefined, label: string): Promise<void> =>
    this.change(label, ({ conditions: _old, ...table }) => (conditions === undefined ? table : { ...table, conditions }));

  /**
   * Places a gate on every stain of the table that begins at a percentile of
   * the control's cells, and shows its share beside the stain: percent
   * positive. A bright tail of the control can be left out first. One step of
   * undo.
   */
  async addPositive(percentile: number, leaveOutTail: boolean): Promise<void> {
    const table = this.current();
    if (!table) return;
    const report = await this.main.command<PositiveReport>("gates.auto.positive", { table: table.id, group: this.state.group, percentile, leave_out_tail: leaveOutTail });
    if (report === null) return;
    const { text, notes } = positiveOutcome(report);
    this.main.toast("info", text, notes);
    await this.load();
  }

  setSettings = (settings: boolean): void => this.set({ settings });

  setMath = (math: boolean): void => this.set({ math });

  /** Asks where to save, and writes the table there as Excel or CSV. The math needs Excel, for its own sheet. */
  async exportTable(): Promise<void> {
    const table = this.current();
    if (!table) return;
    const { group, math } = this.state;
    const path = await this.main.host.pickSavePath({
      title: math ? "Export the table with its math" : "Export the table",
      defaultName: `${table.name}.xlsx`,
      filters: [{ name: "Excel workbook", extensions: ["xlsx"] }, ...(math ? [] : [{ name: "CSV", extensions: ["csv"] }])],
    });
    if (path === null) return;
    await this.main.perform(`Exporting ${table.name}`, async () => {
      const report = await this.main.host.call<TableExported>("tables.export", { id: table.id, group, path, math });
      const what = table.conditions === undefined ? "sample" : "condition";
      const rows = report.rows === 1 ? `1 ${what}` : `${report.rows.toLocaleString("en-US")} ${what}s`;
      const wells = what === "condition" && /\.xlsx$/i.test(path) ? " The wells behind them are on the sheet Wells." : "";
      const sheet = math ? `${wells} The math is on the sheet Math.` : wells;
      this.main.toast("info", `Exported ${table.name}: ${rows}, ${report.columns} columns.${sheet}`, [report.path, ...report.problems]);
    });
  }

  /**
   * Asks where to save, and writes the table in the long layout a Tableau
   * data connection reads: one row per sample and statistic, one header
   * row, full precision, the well and its plate row and column.
   */
  async exportForTableau(): Promise<void> {
    const table = this.current();
    if (!table) return;
    const { group } = this.state;
    const path = await this.main.host.pickSavePath({
      title: "Export the table for Tableau",
      defaultName: `${table.name} (Tableau).xlsx`,
      filters: [
        { name: "Excel workbook", extensions: ["xlsx"] },
        { name: "CSV", extensions: ["csv"] },
      ],
    });
    if (path === null) return;
    await this.main.perform(`Exporting ${table.name} for Tableau`, async () => {
      const report = await this.main.host.call<TableExported>("tables.export", { id: table.id, group, path, layout: "tableau" });
      const rows = report.rows === 1 ? "1 row" : `${report.rows.toLocaleString("en-US")} rows`;
      this.main.toast("info", `Exported ${table.name} for Tableau: ${rows}.`, [report.path, ...report.problems]);
    });
  }
}

const stores = new WeakMap<Store, TablesStore>();

export function tablesStore(main: Store): TablesStore {
  let store = stores.get(main);
  if (store === undefined) {
    store = new TablesStore(main);
    stores.set(main, store);
  }
  return store;
}

export function useTablesState(store: TablesStore): TablesState {
  return useSyncExternalStore(store.subscribe, store.get);
}
