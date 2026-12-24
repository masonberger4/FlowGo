import "../../styles/platemap.css";
import { useEffect, useMemo } from "react";
import { groupStore, useGroupState } from "../../state/groups";
import { plateMapStore, usePlateMapState, type MapPreview } from "../../state/platemap";
import { useAppState, useStore } from "../../state/store";
import { plural } from "../gateTree";
import { plateSources } from "../heatmap/plate";
import { CloseIcon } from "../icons";
import { useEscape } from "../keys";

/** The most lines the preview draws. */
const SHOWN = 400;

const EXAMPLE = "Well\tCell line\tStain\tDose\nA1\tHeLa\tPE\t10\nA2\tHeLa\tPE\t100";

function summary({ rows, samples, changes }: MapPreview): string {
  const parts = [`${rows.length.toLocaleString("en-US")} of ${plural(samples, "sample", "samples")} in the map`];
  if (changes.set > 0) parts.push(`${changes.set.toLocaleString("en-US")} new`);
  if (changes.replaced > 0) parts.push(`${changes.replaced.toLocaleString("en-US")} replaced`);
  if (changes.cleared > 0) parts.push(`${changes.cleared.toLocaleString("en-US")} taken away`);
  if (changes.same > 0) parts.push(`${changes.same.toLocaleString("en-US")} unchanged`);
  return parts.join(" · ");
}

/**
 * Paste or import what each well holds. The engine reads the map and finds
 * the samples; this shows what each sample would get before anything is set.
 */
export function PlateMap() {
  const store = useStore();
  const map = plateMapStore(store);
  const state = usePlateMapState(map);
  const { samples, selected, workspace, busy } = useAppState();
  const { groups } = useGroupState(groupStore(store));

  const sources = useMemo(() => {
    const all = plateSources(samples, groups);
    return selected.size === 0
      ? all
      : [...all, { key: "selected", label: "Selected samples", samples: samples.filter((s) => selected.has(s.id)).map((s) => s.id) }];
  }, [samples, groups, selected]);
  const source = sources.find((row) => row.key === state.source) ?? sources[0];
  const ids = (source?.samples ?? []).join(",");

  // An undo or a new sample changes what the map would do.
  useEffect(() => {
    if (state.open) map.setSamples(ids === "" ? [] : ids.split(",").map(Number));
  }, [map, state.open, ids, workspace.revision]);

  useEscape(state.open, map.hide);

  if (!state.open) return null;

  const { preview } = state;
  const columns = state.columns ?? preview?.columns ?? [];
  // The cells are those of the last answer, whose columns may be older than the choices.
  const cells = preview?.columns.filter((column) => column.used) ?? [];
  const changes = preview?.changes;
  const nothing = changes !== undefined && changes.set + changes.replaced + changes.cleared === 0;
  const ready = preview !== null && !state.loading && preview.problems.length === 0 && !nothing && busy === null;

  return (
    <div className="fj-veil">
      <div className="fj-sheet platemap-sheet" role="dialog" aria-modal="true" aria-label="Plate map">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">Plate map</span>
            <h2>What each well holds</h2>
          </div>
          <div className="fj-space" />
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={map.hide}>
            <CloseIcon />
          </button>
        </header>
        <div className="platemap-body">
          <div className="platemap-input">
            <label>
              Samples
              <select aria-label="Samples" value={source?.key ?? "all"} onChange={(event) => map.setSource(event.target.value)}>
                {sources.map((row) => (
                  <option key={row.key} value={row.key}>
                    {row.label} ({row.samples.length.toLocaleString("en-US")})
                  </option>
                ))}
              </select>
            </label>
            <label className="platemap-paste">
              Paste the map from Excel
              <textarea
                aria-label="Plate map text"
                placeholder={EXAMPLE}
                spellCheck={false}
                wrap="off"
                value={state.text}
                onChange={(event) => map.setText(event.target.value)}
              />
            </label>
            <div className="platemap-file">
              <button type="button" className="button" onClick={() => void map.chooseFile()}>
                Choose a file…
              </button>
              <span className="clip" title={state.path ?? undefined}>
                {state.path === null ? "Excel or CSV" : state.path.split(/[\\/]/).pop()}
              </span>
            </div>
            {preview !== null && preview.sheets.length > 1 && (
              <label>
                Sheet
                <select aria-label="Sheet" value={preview.sheet ?? ""} onChange={(event) => map.setSheet(event.target.value)}>
                  {preview.sheets.map((sheet) => (
                    <option key={sheet} value={sheet}>
                      {sheet}
                    </option>
                  ))}
                </select>
              </label>
            )}
            <label className="platemap-tick">
              <input
                type="checkbox"
                checked={state.everyPlate}
                onChange={(event) => map.setEveryPlate(event.target.checked)}
              />
              Every plate has this layout
            </label>
            <p className="derived-hint">
              Use a Well column and one column for each thing, or plate layouts with 1, 2, 3 along the top and A, B, C down the
              side. A Plate column tells plates apart.
            </p>
            <button type="button" className="button" title="An Excel list of these samples, with columns to fill in" onClick={() => void map.saveList()}>
              Save a list to fill in…
            </button>
          </div>
          <div className="platemap-preview" aria-busy={state.loading}>
            {state.problem !== null && <p className="derived-problem">{state.problem}</p>}
            {preview?.problems.map((problem) => (
              <p key={problem} className="derived-problem">
                {problem}
              </p>
            ))}
            {preview !== null && <p className="platemap-summary">{summary(preview)}</p>}
            {preview?.notes.map((note) => (
              <p key={note} className="derived-hint">
                {note}
              </p>
            ))}
            {preview === null ? (
              state.problem === null && <p className="derived-none">{state.loading ? "Reading…" : "The samples and what they get show here."}</p>
            ) : (
              <>
                <div className="platemap-columns" role="group" aria-label="Columns">
                  {columns.map((column) => (
                    <span key={column.from} className="platemap-column">
                      <input
                        type="checkbox"
                        aria-label={`Use ${column.from}`}
                        checked={column.used}
                        onChange={(event) => map.setColumn(column.from, { used: event.target.checked })}
                      />
                      <input
                        aria-label={`Name of ${column.from}`}
                        title="The keyword this column sets"
                        value={column.name}
                        disabled={!column.used}
                        onChange={(event) => map.setColumn(column.from, { name: event.target.value })}
                      />
                    </span>
                  ))}
                </div>
                <div className="platemap-rows">
                  <table className="fj-table">
                    <thead>
                      <tr>
                        <th>Well</th>
                        <th>Sample</th>
                        {cells.map((column) => (
                          <th key={column.from}>{column.name}</th>
                        ))}
                      </tr>
                    </thead>
                    <tbody>
                      {preview.rows.slice(0, SHOWN).map((row) => (
                        <tr key={row.sample}>
                          <td>{row.well ?? ""}</td>
                          <td className="platemap-name" title={[row.name, row.plate].filter(Boolean).join(" · ")}>
                            {row.name}
                          </td>
                          {row.values.map((value, at) => (
                            <td key={cells[at]?.from ?? at}>{value ?? ""}</td>
                          ))}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                  {preview.rows.length > SHOWN && (
                    <p className="derived-hint">
                      The first {SHOWN} of {preview.rows.length.toLocaleString("en-US")} samples.
                    </p>
                  )}
                </div>
              </>
            )}
          </div>
        </div>
        <footer className="platemap-foot">
          <span className="derived-hint">
            {nothing && preview?.problems.length === 0
              ? "The samples have these values already."
              : "Kept in the workspace as keywords. The FCS files are not changed."}
          </span>
          <button type="button" className="button" onClick={map.hide}>
            Cancel
          </button>
          <button type="button" className="button primary" disabled={!ready} onClick={() => void map.apply()}>
            Apply
          </button>
        </footer>
      </div>
    </div>
  );
}
