import { useEffect, useState } from "react";
import "../../styles/tables.css";
import {
  TABLE_STATS,
  tablesStore,
  tableStat,
  useTablesState,
  type ColumnRecord,
  type TableRow,
} from "../../state/tables";
import { useAppState, useStore } from "../../state/store";
import { CloseIcon } from "../icons";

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

/**
 * The table editor: tables of statistics and keywords, one row per sample
 * of a group, previewed as FlowJo would export them and written to Excel
 * or CSV.
 */
export function TableEditor() {
  const store = useStore();
  const tables = tablesStore(store);
  const state = useTablesState(tables);
  const { workspace, busy } = useAppState();
  const [draft, setDraft] = useState<Draft>(BLANK);

  // An undo or a redo changes the tables.
  useEffect(() => {
    if (state.open) void tables.load();
  }, [tables, state.open, workspace.revision]);

  useEffect(() => {
    if (!state.open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") tables.hide();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [tables, state.open]);

  if (!state.open) return null;

  const table: TableRow | null = state.tables.find((row) => row.id === state.current) ?? null;
  const column = columnOf(draft);
  const idle = busy === null;
  const ancestors = draft.path === "" ? [] : draft.path.split("/").slice(0, -1);

  return (
    <div className="fj-veil">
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
        <div className="tables-body">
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
                      onChange={(event) => setDraft({ ...draft, keyword: event.target.value })}
                    />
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
          <section className="tables-main">
            {table === null ? (
              <p className="derived-none">Make a table to start.</p>
            ) : (
              <>
                <div className="tables-bar">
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
                  <label>
                    Rows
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
                    title="One header row and one row per sample and statistic, for a Tableau data connection"
                    disabled={!idle || table.columns.every((c) => c.hidden)}
                    onClick={() => void tables.exportForTableau()}
                  >
                    Export for Tableau…
                  </button>
                </div>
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
                <div className="tables-preview">
                  <h3>
                    Preview{state.loading && " (computing…)"}
                    {state.preview?.cut && ` (first ${state.preview.rows.length - 2} of ${state.preview.samples.toLocaleString("en-US")} samples)`}
                  </h3>
                  {state.preview === null || state.preview.headers.length === 0 ? (
                    <p className="derived-none">{table.columns.length === 0 ? "Add a column to see the table." : "Nothing to show."}</p>
                  ) : (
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
                            {row.cells.map((cell, i) => (
                              <td key={i}>{cell}</td>
                            ))}
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  )}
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
