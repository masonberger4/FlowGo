import "../../styles/platemap.css";
import { useEffect, useMemo, useState } from "react";
import type { PopulationRow, ScaleRow } from "../../engine/types";
import { heldColumns, startOverlays } from "../../state/conditions";
import { groupStore, useGroupState } from "../../state/groups";
import type { LayoutStore, YMode } from "../../state/layouts";
import { plateMapStore } from "../../state/platemap";
import { useAppState, useStore } from "../../state/store";
import { plateSources, populationPaths } from "../heatmap/plate";
import { CloseIcon } from "../icons";
import { useEscape } from "../keys";
import { parameterTitle } from "../statistics";

const SEPARATOR = "\u0000";
/** How many samples are looked through for one that has populations. */
const TREES_TRIED = 8;

/**
 * Makes a page of overlays for a plate in one step: a plot for each value of
 * one plate-map column, and in it a curve for each value of another. The
 * engine makes the page; this only asks what to show.
 */
export function Overlays({ layouts, onClose }: { layouts: LayoutStore; onClose: () => void }) {
  const store = useStore();
  const { samples, selected, workspace, busy } = useAppState();
  const { groups } = useGroupState(groupStore(store));
  const [sourceKey, setSource] = useState(selected.size > 1 ? "selected" : "all");
  const [parameters, setParameters] = useState<ScaleRow[]>([]);
  const [populations, setPopulations] = useState<PopulationRow[]>([]);
  // What the person chose; null stands for the suggestion.
  const [x, setX] = useState<string | null>(null);
  const [path, setPath] = useState<string | null>(null);
  const [curves, setCurves] = useState<string | null>(null);
  const [plots, setPlots] = useState<string | null>(null);
  const [second, setSecond] = useState("");
  const [control, setControl] = useState("");
  const [mode, setMode] = useState<YMode>("modal");
  const [gates, setGates] = useState(true);

  const sources = useMemo(() => {
    const all = plateSources(samples, groups);
    return selected.size === 0
      ? all
      : [...all, { key: "selected", label: "Selected samples", samples: samples.filter((s) => selected.has(s.id)).map((s) => s.id) }];
  }, [samples, groups, selected]);
  const ids = useMemo(() => (sources.find((row) => row.key === sourceKey) ?? sources[0])?.samples ?? [], [sources, sourceKey]);
  const columns = useMemo(() => {
    const within = new Set(ids);
    return heldColumns(samples.filter((sample) => within.has(sample.id)));
  }, [samples, ids]);

  useEffect(() => {
    let current = true;
    void (async () => {
      const first = ids[0];
      const rows = first === undefined ? [] : await layouts.parameters(first);
      let found: PopulationRow[] = [];
      for (const sample of ids.slice(0, TREES_TRIED)) {
        found = (await layouts.populations(sample))?.populations ?? [];
        if (!current || found.length > 0) break;
      }
      if (!current) return;
      setParameters(rows);
      setPopulations(found);
    })();
    return () => {
      current = false;
    };
  }, [layouts, ids, workspace.revision]);

  useEscape(true, onClose);

  const start = startOverlays(columns);
  const has = (name: string | null) => columns.some((column) => column.name === name);
  const curvesBy = has(curves) ? (curves ?? "") : start.curves;
  const plotsBy = plots === "" ? "" : has(plots) ? (plots ?? "") : start.plots;
  const firstPlots = plotsBy === curvesBy ? "" : plotsBy;
  const secondPlots = firstPlots !== "" && has(second) && second !== curvesBy && second !== firstPlots ? second : "";
  const values = columns.find((column) => column.name === curvesBy)?.values ?? [];
  const usedControl = values.includes(control) ? control : "";

  const paths = populationPaths(populations);
  // The gates the plate ends with are the ones results are read from.
  const deepest = paths.reduce<string[]>((best, choice) => (choice.path.length > best.length ? choice.path : best), []);
  const shownPath = path !== null && (path === "" || paths.some((choice) => choice.path.join(SEPARATOR) === path)) ? path : deepest.join(SEPARATOR);
  const marker = parameters.find((row) => row.calculated && row.label) ?? parameters.find((row) => row.label) ?? parameters[0];
  const shownX = parameters.some((row) => row.name === x) ? (x ?? "") : (marker?.name ?? "");

  const make = async () => {
    const done = await layouts.overlays({
      samples: ids,
      curves: curvesBy,
      plots: [firstPlots, secondPlots].filter((name) => name !== ""),
      ...(usedControl === "" ? {} : { control: usedControl }),
      path: shownPath === "" ? [] : shownPath.split(SEPARATOR),
      x_param: shownX,
      y_mode: mode,
      gates,
    });
    if (done) onClose();
  };

  const names = (without: string[]) =>
    columns
      .filter((column) => !without.includes(column.name))
      .map((column) => (
        <option key={column.name} value={column.name}>
          {column.name} ({column.values.length})
        </option>
      ));

  return (
    <div className="fj-veil">
      <div className="fj-sheet overlays-sheet" role="dialog" aria-modal="true" aria-label="Overlays by condition">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">New layout</span>
            <h2>Overlays by condition</h2>
          </div>
          <div className="fj-space" />
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={onClose}>
            <CloseIcon />
          </button>
        </header>
        <div className="overlays-body">
          <label>
            Samples
            <select aria-label="Samples" value={sources.some((row) => row.key === sourceKey) ? sourceKey : "all"} onChange={(event) => setSource(event.target.value)}>
              {sources.map((row) => (
                <option key={row.key} value={row.key}>
                  {row.label} ({row.samples.length.toLocaleString("en-US")})
                </option>
              ))}
            </select>
          </label>
          {columns.length === 0 ? (
            <p className="derived-none">
              First say what the wells hold.{" "}
              <button
                type="button"
                className="button quiet"
                onClick={() => {
                  onClose();
                  plateMapStore(store).show();
                }}
              >
                Plate map…
              </button>
            </p>
          ) : (
            <>
              <label>
                Population
                <select aria-label="Population" value={shownPath} onChange={(event) => setPath(event.target.value)}>
                  <option value="">All events</option>
                  {paths.map((choice) => (
                    <option key={choice.label} value={choice.path.join(SEPARATOR)}>
                      {choice.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Parameter
                <select aria-label="Parameter" value={shownX} onChange={(event) => setX(event.target.value)}>
                  {parameters.map((row) => (
                    <option key={row.index} value={row.name}>
                      {row.label ? `${parameterTitle(row)} (${row.name})` : row.name}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                A curve for each
                <select aria-label="A curve for each" value={curvesBy} onChange={(event) => setCurves(event.target.value)}>
                  {names([])}
                </select>
              </label>
              <label>
                A plot for each
                <select aria-label="A plot for each" value={firstPlots} onChange={(event) => setPlots(event.target.value)}>
                  <option value="">One plot for all</option>
                  {names([curvesBy])}
                </select>
              </label>
              {firstPlots !== "" && columns.length > 2 && (
                <label>
                  With a column of plots for each
                  <select aria-label="With a column of plots for each" value={secondPlots} onChange={(event) => setSecond(event.target.value)}>
                    <option value="">None</option>
                    {names([curvesBy, firstPlots])}
                  </select>
                </label>
              )}
              <label>
                Control, in grey behind the others
                <select aria-label="Control" value={usedControl} onChange={(event) => setControl(event.target.value)}>
                  <option value="">None</option>
                  {values.map((value) => (
                    <option key={value} value={value}>
                      {value}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Height of the curves
                <select aria-label="Height of the curves" value={mode} onChange={(event) => setMode(event.target.value === "count" ? "count" : "modal")}>
                  <option value="modal">Percent of highest</option>
                  <option value="count">Count</option>
                </select>
              </label>
              <label className="platemap-tick">
                <input type="checkbox" checked={gates} onChange={(event) => setGates(event.target.checked)} />
                Show gates and percentages
              </label>
            </>
          )}
        </div>
        <footer className="platemap-foot">
          <span className="derived-hint">Each well keeps its own curve. Wells that hold the same share a color.</span>
          <button type="button" className="button" onClick={onClose}>
            Cancel
          </button>
          <button type="button" className="button primary" disabled={columns.length === 0 || shownX === "" || busy !== null} onClick={() => void make()}>
            Make layout
          </button>
        </footer>
      </div>
    </div>
  );
}
