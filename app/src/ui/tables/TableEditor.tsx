import { useEffect, useState } from "react";
import "../../styles/tables.css";
import {
  starterColumns,
  TABLE_STATS,
  tablesStore,
  tableStat,
  useTablesState,
  type ColumnRecord,
  type PreviewRow,
  type StarterTable,
  type TablePreview,
  type TableRow,
  type TablesState,
} from "../../state/tables";
import { conditionsLine, countsCells, heldColumns } from "../../state/conditions";
import { plateMapStore } from "../../state/platemap";
import { useAppState, useStore } from "../../state/store";
import type { MathRequest } from "../../state/math";
import { CloseIcon } from "../icons";
import { useEscape } from "../keys";
import { ConditionsForm } from "./ConditionsForm";
import { ConditionsGrid } from "./ConditionsGrid";
import { TableNumber } from "./TableNumber";

interface Draft {
  kind: "statistic" | "keyword" | "formula";
  /** The population's path joined by "/", or "" for all events. */
  path: string;
  stat: string;
  parameter: string;
  percentile: string;
  of: string;
  keyword: string;
  /** FlowJo's formula, over other columns named by header. */
  formula: string;
  /** The formula column's header. */
  header: string;
}

const BLANK: Draft = { kind: "statistic", path: "", stat: "count", parameter: "", percentile: "50", of: "", keyword: "", formula: "", header: "" };

/** The parts of a row by condition that are calculated. */
const CALCULATED: ReadonlySet<string> = new Set(["mean", "sd", "n", "compare"]);

/** How many rows a preview has. */
function rowsOf(preview: TablePreview, byCondition: boolean): string {
  const count = byCondition ? preview.rows.length : preview.samples;
  return `${count.toLocaleString("en-US")} ${byCondition ? "condition" : "sample"}${count === 1 ? "" : "s"}`;
}

/** FlowJo's reference to a column of the table, by header. */
function cellReference(header: string): string {
  return `<Cell column="${header}"/>`;
}

/** The column the form describes, or null when something is missing. */
function columnOf(draft: Draft): ColumnRecord | null {
  if (draft.kind === "formula") {
    const formula = draft.formula.trim();
    if (formula === "") return null;
    const header = draft.header.trim();
    return header === "" ? { kind: "formula", formula } : { kind: "formula", formula, rename: header };
  }
  if (draft.kind === "keyword") {
    const name = draft.keyword.trim();
    return name === "" ? null : { kind: "keyword", name };
  }
  const path = draft.path === "" ? [] : draft.path.split("/");
  const spec = tableStat(draft.stat);
  if (spec.parameter && draft.parameter === "") return null;
  const column: ColumnRecord = { kind: "statistic", path, stat: draft.stat };
  if (spec.parameter) column.parameter = draft.parameter;
  if (draft.stat === "percentile") {
    const percentile = Number(draft.percentile);
    if (!Number.isFinite(percentile) || percentile < 0 || percentile > 100) return null;
    column.percentile = percentile;
  }
  if (draft.stat === "freq_of") {
    if (draft.of === "") return null;
    column.of = draft.of;
  }
  return column;
}

const STARTERS: { kind: StarterTable; name: string; without: string }[] = [
  { kind: "percent", name: "Percent of parent", without: "Draw a gate first: this table has a column for each population." },
  { kind: "counts", name: "Event counts", without: "" },
  { kind: "medians", name: "Median of each stained marker", without: "The sample's file names no stained markers." },
];

/** What the editor shows while there are no tables: a few to start from. */
function Starters({
  state,
  idle,
  onCreate,
}: {
  state: TablesState;
  idle: boolean;
  onCreate: (start: { name?: string; columns?: ColumnRecord[] }) => void;
}) {
  const inside = state.picked.length === 0 ? "all events" : state.picked.join(" / ");
  return (
    <div className="tables-start">
      <h3>No tables yet</h3>
      <p>Start with one row per sample and:</p>
      {STARTERS.map(({ kind, name, without }) => {
        const columns = starterColumns(kind, state);
        const what = kind === "medians" ? `A column for each stained marker, in ${inside}.` : "A column for each population.";
        return (
          <button
            key={kind}
            type="button"
            className="button tables-starter"
            title={columns.length === 0 ? without : what}
            disabled={!idle || columns.length === 0}
            onClick={() => onCreate({ name, columns })}
          >
            {name}
          </button>
        );
      })}
      <button type="button" className="button" disabled={!idle} onClick={() => onCreate({})}>
        Empty table
      </button>
    </div>
  );
}

/**
 * The table editor: tables of statistics and keywords, one row per sample
 * of a group, previewed as FlowJo would export them and written to Excel
 * or CSV.
 */
export function TableEditor() {
  const store = useStore();
  const tables = tablesStore(store);
  const state = useTablesState(tables);
  const { workspace, busy, samples } = useAppState();
  const [draft, setDraft] = useState<Draft>(BLANK);

  // An undo or a redo changes the tables.
  useEffect(() => {
    if (state.open) void tables.load();
  }, [tables, state.open, workspace.revision]);

  useEscape(state.open, tables.hide);

  if (!state.open) return null;

  const table: TableRow | null = state.tables.find((row) => row.id === state.current) ?? null;
  const column = columnOf(draft);
  const idle = busy === null;
  // Without a table there is only the way to make one.
  const settings = state.settings || table === null;
  // The preview shows the columns that are not hidden, in order.
  const shown = table === null ? [] : table.columns.flatMap((col, at) => (col.hidden ? [] : [at]));
  // What the preview's columns hold, when its rows are conditions.
  const places = state.preview?.places ?? null;
  const members = state.groups.find((group) => group.id === state.group)?.members;
  const covered = members === undefined ? samples : samples.filter((sample) => members.includes(sample.id));
  /** Opens the math of a cell of the preview. Keywords and empty cells are not calculated. */
  const mathOf = (row: PreviewRow, visible: number): MathRequest | null => {
    if (table === null || state.loading || row.cells[visible] === "") return null;
    if (places !== null) {
      const place = places[visible];
      if (place === undefined || !CALCULATED.has(place.part)) return null;
      return {
        command: "math.condition",
        args: { id: table.id, group: state.group, column: place.column, part: place.part, values: row.holds },
      };
    }
    const at = shown[visible];
    if (at === undefined) return null;
    if (table.columns[at]?.kind === "keyword") return null;
    const cell = row.sample === null ? { summary: row.label === "SD" ? "sd" : "mean" } : { sample: row.sample };
    return { command: "math.table", args: { id: table.id, group: state.group, column: at, ...cell } };
  };
  const ancestors = draft.path === "" ? [] : draft.path.split("/").slice(0, -1);

  return (
    <div className="fj-veil tables-veil">
      <div className="fj-sheet tables-sheet" role="dialog" aria-modal="true" aria-label="Tables">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">Table editor</span>
            <h2>{table?.name ?? "No table"}</h2>
          </div>
          <div className="fj-space" />
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={tables.hide}>
            <CloseIcon />
          </button>
        </header>
        <div className={settings ? "tables-body" : "tables-body folded"}>
          {settings && (
            <aside className="tables-side">
              <div className="tables-list" role="listbox" aria-label="Tables list">
                {state.tables.map((row) => (
                  <div
                    key={row.id}
                    role="option"
                    aria-selected={row.id === state.current}
                    className={row.id === state.current ? "tables-item picked" : "tables-item"}
                    onClick={() => tables.pick(row.id)}
                  >
                    {row.name}
                  </div>
                ))}
                {state.tables.length === 0 && <p className="derived-none">No tables yet.</p>}
              </div>
              <div className="derived-buttons">
                <button type="button" className="button" disabled={!idle} onClick={() => void tables.create()}>
                  New table
                </button>
                <button type="button" className="button quiet" disabled={!idle || table === null} onClick={() => void tables.remove()}>
                  Remove
                </button>
              </div>
              {table !== null && (
                <form
                  className="derived-form"
                  onSubmit={(event) => {
                    event.preventDefault();
                    if (column !== null) void tables.addColumn(column).then(() => setDraft((now) => ({ ...now, keyword: "", formula: "", header: "" })));
                  }}
                >
                  <h3>Add a column</h3>
                  <label>
                    Shows
                    <select
                      aria-label="Column kind"
                      value={draft.kind}
                      onChange={(event) => setDraft({ ...draft, kind: event.target.value as Draft["kind"] })}
                    >
                      <option value="statistic">A statistic</option>
                      <option value="keyword">A keyword</option>
                      <option value="formula">A formula</option>
                    </select>
                  </label>
                  {draft.kind === "formula" ? (
                    <>
                      <label>
                        Header
                        <input
                          aria-label="Formula header"
                          value={draft.header}
                          placeholder="Twice the count"
                          onChange={(event) => setDraft({ ...draft, header: event.target.value })}
                        />
                      </label>
                      <label>
                        Insert reference
                        <select
                          aria-label="Insert reference"
                          value=""
                          onChange={(event) => {
                            if (event.target.value !== "")
                              setDraft({ ...draft, formula: draft.formula + cellReference(event.target.value) });
                          }}
                        >
                          <option value="">Choose a column…</option>
                          {table.headers.map((header, at) => (
                            <option key={`${at}-${header}`} value={header}>
                              {header}
                            </option>
                          ))}
                        </select>
                      </label>
                      <label>
                        Formula
                        <textarea
                          aria-label="Formula"
                          value={draft.formula}
                          rows={3}
                          placeholder={`${cellReference("Header")}*2`}
                          onChange={(event) => setDraft({ ...draft, formula: event.target.value })}
                        />
                      </label>
                    </>
                  ) : draft.kind === "keyword" ? (
                    <label>
                      Keyword
                      <input
                        aria-label="Keyword name"
                        value={draft.keyword}
                        placeholder="$WELLID"
                        list="table-keywords"
                        onChange={(event) => setDraft({ ...draft, keyword: event.target.value })}
                      />
                      <datalist id="table-keywords">
                        {[...new Set(samples.flatMap((sample) => Object.keys(sample.labels ?? {})))].map((name) => (
                          <option key={name} value={name} />
                        ))}
                      </datalist>
                    </label>
                  ) : (
                    <>
                      <label>
                        Population
                        <select
                          aria-label="Population"
                          value={draft.path}
                          onChange={(event) => setDraft({ ...draft, path: event.target.value, of: "" })}
                        >
                          <option value="">All events</option>
                          {state.paths.map((path) => (
                            <option key={path.join("/")} value={path.join("/")}>
                              {path.join(" / ")}
                            </option>
                          ))}
                        </select>
                      </label>
                      <label>
                        Statistic
                        <select
                          aria-label="Statistic"
                          value={draft.stat}
                          onChange={(event) => setDraft({ ...draft, stat: event.target.value })}
                        >
                          {TABLE_STATS.map((row) => (
                            <option key={row.stat} value={row.stat}>
                              {row.label}
                            </option>
                          ))}
                        </select>
                      </label>
                      {tableStat(draft.stat).parameter && (
                        <label>
                          Parameter
                          <select
                            aria-label="Parameter"
                            value={draft.parameter}
                            onChange={(event) => setDraft({ ...draft, parameter: event.target.value })}
                          >
                            <option value="">Choose…</option>
                            {state.parameters.map((row) => (
                              <option key={row.name} value={row.name}>
                                {row.label ? `${row.name} :: ${row.label}` : row.name}
                              </option>
                            ))}
                          </select>
                        </label>
                      )}
                      {draft.stat === "percentile" && (
                        <label>
                          Percentile
                          <input
                            aria-label="Percentile"
                            type="number"
                            min={0}
                            max={100}
                            value={draft.percentile}
                            onChange={(event) => setDraft({ ...draft, percentile: event.target.value })}
                          />
                        </label>
                      )}
                      {draft.stat === "freq_of" && (
                        <label>
                          Of
                          <select aria-label="Ancestor" value={draft.of} onChange={(event) => setDraft({ ...draft, of: event.target.value })}>
                            <option value="">Choose…</option>
                            {ancestors.map((name) => (
                              <option key={name} value={name}>
                                {name}
                              </option>
                            ))}
                          </select>
                        </label>
                      )}
                    </>
                  )}
                  <div className="derived-buttons">
                    <button type="submit" className="button primary" disabled={column === null || !idle}>
                      Add column
                    </button>
                  </div>
                </form>
              )}
            </aside>
          )}
          <section className="tables-main">
            {table === null ? (
              state.ready && <Starters state={state} idle={idle} onCreate={(start) => void tables.create(start)} />
            ) : (
              <>
                <div className="tables-bar">
                  <button
                    type="button"
                    className="button"
                    aria-expanded={settings}
                    title={settings ? "Show the table alone" : "Show the tables, the columns and what makes a row"}
                    onClick={() => tables.setSettings(!settings)}
                  >
                    {settings ? "Hide settings" : "Settings"}
                  </button>
                  {!settings && state.tables.length > 1 && (
                    <label>
                      Table
                      <select aria-label="Table" value={table.id} onChange={(event) => tables.pick(Number(event.target.value))}>
                        {state.tables.map((row) => (
                          <option key={row.id} value={row.id}>
                            {row.name}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}
                  {settings && (
                    <label>
                      Name
                      <input
                        key={`${table.id}-${table.name}`}
                        aria-label="Table name"
                        defaultValue={table.name}
                        onBlur={(event) => {
                          const name = event.target.value.trim();
                          if (name !== "" && name !== table.name) void tables.rename(name);
                        }}
                      />
                    </label>
                  )}
                  <label>
                    Samples
                    <select
                      aria-label="Rows"
                      value={state.group ?? ""}
                      onChange={(event) => tables.pickGroup(event.target.value === "" ? null : Number(event.target.value))}
                    >
                      <option value="">Every sample</option>
                      {state.groups.map((group) => (
                        <option key={group.id} value={group.id}>
                          {group.name} ({group.members.length})
                        </option>
                      ))}
                    </select>
                  </label>
                  <div className="fj-space" />
                  <label className="tables-math" title="Adds a sheet to the Excel file with the formula, the values that went in and each step of every number">
                    <input type="checkbox" checked={state.math} onChange={(event) => tables.setMath(event.target.checked)} />
                    With the math
                  </label>
                  <button
                    type="button"
                    className="button primary"
                    disabled={!idle || table.columns.every((c) => c.hidden)}
                    onClick={() => void tables.exportTable()}
                  >
                    Export…
                  </button>
                  <button
                    type="button"
                    className="button"
                    title={`One header row and one row per ${table.conditions === undefined ? "sample" : "condition"} and statistic, for a Tableau data connection`}
                    disabled={!idle || table.columns.every((c) => c.hidden)}
                    onClick={() => void tables.exportForTableau()}
                  >
                    Export for Tableau…
                  </button>
                </div>
                {settings && (
                  <ConditionsForm
                    key={table.id}
                    conditions={table.conditions}
                    columns={heldColumns(covered)}
                    onlyCounts={table.columns.every((col) => col.kind === "keyword" || countsCells(col))}
                    idle={idle}
                    onChange={(conditions, label) => void tables.setConditions(conditions, label)}
                    onPositive={(percentile, leaveOutTail) => void tables.addPositive(percentile, leaveOutTail)}
                    onPlateMap={() => {
                      tables.hide();
                      plateMapStore(store).show();
                    }}
                  />
                )}
                {settings && (
                  <table className="fj-table tables-columns" aria-label="Columns">
                    <thead>
                      <tr>
                        <th>Column</th>
                        <th>Header</th>
                        <th>Hidden</th>
                        <th />
                      </tr>
                    </thead>
                    <tbody>
                      {table.columns.map((col, at) => {
                        const header = table.headers[at] ?? "";
                        return (
                          <tr key={`${at}-${header}`}>
                            <td>{header}</td>
                            <td>
                              <input
                                aria-label={`Header of ${header}`}
                                defaultValue={col.rename ?? ""}
                                placeholder="As FlowJo names it"
                                onBlur={(event) => {
                                  const rename = event.target.value.trim();
                                  if (rename !== (col.rename ?? "")) void tables.setColumn(at, { rename }, "Rename column");
                                }}
                              />
                            </td>
                            <td>
                              <input
                                type="checkbox"
                                aria-label={`Hide ${header}`}
                                checked={col.hidden === true}
                                disabled={!idle}
                                onChange={(event) =>
                                  void tables.setColumn(at, { hidden: event.target.checked }, event.target.checked ? "Hide column" : "Show column")
                                }
                              />
                            </td>
                            <td className="derived-actions">
                              <button type="button" className="button quiet" aria-label={`Move ${header} left`} disabled={!idle || at === 0} onClick={() => void tables.moveColumn(at, -1)}>
                                ↑
                              </button>
                              <button
                                type="button"
                                className="button quiet"
                                aria-label={`Move ${header} right`}
                                disabled={!idle || at === table.columns.length - 1}
                                onClick={() => void tables.moveColumn(at, 1)}
                              >
                                ↓
                              </button>
                              <button type="button" className="button quiet" aria-label={`Remove ${header}`} disabled={!idle} onClick={() => void tables.removeColumn(at)}>
                                Remove
                              </button>
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                )}
                <div className="tables-preview">
                  <h3>
                    {settings || state.preview === null ? "Preview" : rowsOf(state.preview, places !== null)}
                    {state.loading && " (computing…)"}
                    {state.preview?.cut &&
                      (places === null
                        ? ` (first ${state.preview.rows.length - 2} of ${state.preview.samples.toLocaleString("en-US")} samples)`
                        : ` (first ${state.preview.rows.length.toLocaleString("en-US")} conditions)`)}
                  </h3>
                  {!settings && table.conditions !== undefined && <p className="tables-line">{conditionsLine(table.conditions)}</p>}
                  {state.preview === null || state.preview.headers.length === 0 ? (
                    <p className="derived-none">{table.columns.length === 0 ? "Add a column to see the table." : state.loading ? "Computing…" : "Nothing to show."}</p>
                  ) : places !== null ? (
                    <ConditionsGrid preview={state.preview} places={places} columns={table.columns} mathOf={mathOf} />
                  ) : (
                    <div className="tables-grid">
                      <table className="fj-table" aria-label="Preview">
                        <thead>
                          <tr>
                            <th />
                            {state.preview.headers.map((header, at) => (
                              <th key={at}>{header}</th>
                            ))}
                          </tr>
                        </thead>
                        <tbody>
                          {state.preview.rows.map((row, at) => (
                            <tr key={at} className={row.sample === null ? "tables-summary" : undefined}>
                              <th scope="row">{row.label}</th>
                              {row.cells.map((_, i) => (
                                <td key={i}>
                                  <TableNumber row={row} at={i} request={mathOf(row, i)} />
                                </td>
                              ))}
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  )}
                  {state.preview !== null && state.preview.headers.length > 0 && (
                    <p className="derived-none">Click a number to see its math.</p>
                  )}
                  {state.preview?.off_scale !== undefined && <p className="tables-off-scale-note">{state.preview.off_scale}</p>}
                  {state.preview !== null && state.preview.problems.length > 0 && (
                    <details className="derived-hint">
                      <summary>Why some cells are empty</summary>
                      <ul>
                        {state.preview.problems.map((problem) => (
                          <li key={problem}>{problem}</li>
                        ))}
                      </ul>
                    </details>
                  )}
                </div>
              </>
            )}
          </section>
        </div>
      </div>
    </div>
  );
}
