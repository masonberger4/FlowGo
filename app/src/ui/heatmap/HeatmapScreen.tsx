import { BackIcon } from "../comp/icons";
import { useEffect, useMemo } from "react";
import type { StatName } from "../../engine/types";
import type { ThemeName } from "../../plot/colormap";
import { groupStore, useGroupState } from "../../state/groups";
import { heatmapStore, useHeatmapState } from "../../state/heatmap";
import type { MathRequest } from "../../state/math";
import { useAppState, useStore } from "../../state/store";
import { plural } from "../gateTree";
import { MathNumber } from "../math/MathNumber";
import { parameterTitle } from "../statistics";
import {
  formatHeat,
  formatShort,
  HEAT_STATS,
  heatColour,
  heatPosition,
  heatStat,
  plateGrid,
  plateSources,
  plateText,
  populationPaths,
  rowLetter,
  type HeatCell,
} from "./plate";
import { HEAT_SCHEMES, heatRamp, heatScheme } from "./schemes";
import { useEscape } from "../keys";
import { labelLines } from "../samples";

/** The separator of a population's path inside an option's value. */
const SEPARATOR = "\u001f";

function themeName(): ThemeName {
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

/** The plate heat map: one statistic of one population, a colour per well. */
export function HeatmapScreen() {
  const store = useStore();
  const heat = heatmapStore(store);
  const state = useHeatmapState(heat);
  const { samples, workspace } = useAppState();
  const { groups } = useGroupState(groupStore(store));

  const sources = useMemo(() => plateSources(samples, groups), [samples, groups]);
  const source = sources.find((row) => row.key === state.source) ?? sources[0];
  const ids = source?.samples ?? [];
  const idsKey = ids.join(",");

  useEscape(true, heat.hide);

  // The plate is computed again when its samples or the workspace change.
  useEffect(() => {
    void heat.load(idsKey === "" ? [] : idsKey.split(",").map(Number));
  }, [heat, idsKey, workspace.revision]);

  const scheme = heatScheme(state.scheme);
  const ramp = useMemo(() => heatRamp(scheme.key, themeName(), state.reversed), [scheme.key, state.reversed]);
  const stat = heatStat(state.stat);
  const paths = useMemo(() => populationPaths(state.populations), [state.populations]);
  const pathValue = state.path.join(SEPARATOR);
  const reply = state.reply;
  const grid = useMemo(() => plateGrid(reply?.cells ?? []), [reply]);
  const low = reply?.low ?? null;
  const high = reply?.high ?? null;
  const picked = reply?.cells.find((cell) => cell.sample === state.picked) ?? null;
  const holds = useMemo(() => new Map(samples.map((sample) => [sample.id, labelLines(sample)])), [samples]);
  const small = grid.columns > 12;

  const open = (cell: HeatCell) => {
    store.select(
      cell.sample,
      "one",
      samples.map((sample) => sample.id),
    );
    heat.hide();
  };

  const copy = () => {
    navigator.clipboard.writeText(plateText(grid)).then(
      () => store.toast("info", "Copied the plate. Paste it into a spreadsheet."),
      () => store.toast("error", "FlowGo could not reach the clipboard."),
    );
  };

  /** The math of a well's number, once the numbers are those of the choices above. */
  const math = (cell: HeatCell | null): MathRequest | null =>
    cell === null || cell.value === null || state.loading
      ? null
      : {
          command: "math.heatmap",
          args: { sample: cell.sample, path: state.path, stat: state.stat, ...(stat.parameter ? { parameter: state.parameter } : {}) },
        };
  /** The well a number at an end of the scale is from. */
  const wellAt = (value: number | null) => reply?.cells.find((cell) => cell.value !== null && cell.value === value) ?? null;

  const what = `${stat.label}${stat.parameter && state.parameter ? ` of ${state.parameter}` : ""}`;
  const where = state.path.length === 0 ? "All events" : state.path.join(" / ");
  const savePicture = () => {
    // "Plate Plate_1" reads as a slip, so a plate already named so keeps its own name.
    const title = !source || source.key === "all" ? null : source.label.replace(/^Plate (?=plate)/i, "");
    void heat.savePicture([title ?? "Heat map", what, ...state.path.slice(-1)].join(" "), title);
  };
  const problems = reply?.cells.filter((cell) => cell.problem !== undefined).length ?? 0;

  return (
    <main className="heat-screen">
      <header className="heat-head">
        <button type="button" className="button quiet" title="Back to the samples (Esc)" onClick={heat.hide}>
          <BackIcon />
          <span>Samples</span>
        </button>
        <h1>Plate heat map</h1>
        <label className="heat-choice">
          <span>Samples</span>
          <select aria-label="Samples" value={source?.key ?? "all"} onChange={(event) => heat.setSource(event.target.value)}>
            {sources.map((row) => (
              <option key={row.key} value={row.key}>
                {row.label} ({row.samples.length})
              </option>
            ))}
          </select>
        </label>
        <label className="heat-choice">
          <span>Population</span>
          <select
            aria-label="Population"
            value={pathValue}
            onChange={(event) => heat.setPath(event.target.value === "" ? [] : event.target.value.split(SEPARATOR))}
          >
            <option value="">All events</option>
            {paths.map((choice) => (
              <option key={choice.label} value={choice.path.join(SEPARATOR)}>
                {choice.label}
              </option>
            ))}
            {state.path.length > 0 && !paths.some((choice) => choice.path.join(SEPARATOR) === pathValue) && (
              <option value={pathValue}>{state.path.join(" / ")}</option>
            )}
          </select>
        </label>
        <label className="heat-choice">
          <span>Statistic</span>
          <select aria-label="Statistic" value={state.stat} onChange={(event) => heat.setStat(event.target.value as StatName)}>
            {HEAT_STATS.map((row) => (
              <option key={row.stat} value={row.stat}>
                {row.label}
              </option>
            ))}
          </select>
        </label>
        {stat.parameter && (
          <label className="heat-choice">
            <span>Parameter</span>
            <select aria-label="Parameter" value={state.parameter ?? ""} onChange={(event) => heat.setParameter(event.target.value)}>
              {state.parameters.map((row) => (
                <option key={row.index} value={row.name}>
                  {row.label ? `${parameterTitle(row)} (${row.name})` : row.name}
                </option>
              ))}
            </select>
          </label>
        )}
        <div className="heat-actions">
          <button type="button" className="button" disabled={!reply || reply.cells.length === 0} onClick={copy}>
            Copy plate
          </button>
          <button
            type="button"
            className="button primary"
            title="Save the plate as a PNG, JPEG, SVG, PDF or PowerPoint file, on white"
            disabled={state.loading || low === null}
            onClick={savePicture}
          >
            Save picture…
          </button>
        </div>
      </header>

      {state.problem !== null ? (
        <p className="heat-note error">{state.problem}</p>
      ) : ids.length === 0 ? (
        <p className="heat-note">There are no samples here yet. Add the FCS files of a plate to see its heat map.</p>
      ) : (
        <div className="heat-body">
          <div
            className={small ? "heat-plate small" : "heat-plate"}
            role="grid"
            aria-label={`${what}, ${where}`}
            aria-busy={state.loading}
            style={{ gridTemplateColumns: `22px repeat(${grid.columns}, minmax(0, 1fr))` }}
          >
            <span />
            {Array.from({ length: grid.columns }, (_, column) => (
              <span key={column} className="heat-axis">
                {column + 1}
              </span>
            ))}
            {grid.wells.map((line, row) => [
              <span key={`row-${row}`} className="heat-axis">
                {rowLetter(row)}
              </span>,
              ...line.map((well) => {
                const cell = well.cell;
                if (cell === null) {
                  return <span key={well.label} className="heat-well empty" role="gridcell" aria-label={`${well.label}: no sample`} />;
                }
                const colour = cell.value === null || low === null || high === null ? null : heatColour(ramp, heatPosition(cell.value, low, high));
                const text = formatHeat(cell.value, stat.percent);
                const more = well.hidden.length > 0 ? ` (and ${plural(well.hidden.length, "more sample", "more samples")})` : "";
                return (
                  <button
                    key={well.label}
                    type="button"
                    role="gridcell"
                    className={`heat-well${colour === null ? " blank" : colour.darkText ? " dark-text" : " light-text"}${cell.sample === state.picked ? " picked" : ""}`}
                    style={colour === null ? undefined : { background: colour.fill }}
                    aria-label={`${well.label}: ${text}`}
                    title={`${[`${well.label}  ${cell.name}${more}`, ...(holds.get(cell.sample) ?? [])].join("\n")}\n${what}: ${text}${cell.problem ? `\n${cell.problem}` : ""}`}
                    onClick={() => heat.pick(cell.sample)}
                    onDoubleClick={() => open(cell)}
                  >
                    {!small && <span className="heat-value">{cell.value === null ? "–" : formatShort(cell.value, stat.percent)}</span>}
                    {well.hidden.length > 0 && <span className="heat-more" aria-hidden="true" />}
                  </button>
                );
              }),
            ])}
          </div>

          <aside className="heat-side">
            <h2>{what}</h2>
            <p className="heat-where">{where}</p>
            <div className="heat-legend" aria-label="Colour scale">
              <div
                className="heat-ramp"
                style={{
                  background: `linear-gradient(to right, ${Array.from({ length: 13 }, (_, step) => heatColour(ramp, step / 12).fill).join(", ")})`,
                }}
              />
              <div className="heat-ends">
                <span className="heat-low" title="The smallest value on the plate">
                  <MathNumber request={math(wellAt(low))}>{formatHeat(low, stat.percent)}</MathNumber>
                </span>
                {scheme.kind === "diverging" && low !== null && high !== null && (
                  <span className="heat-middle" title="Halfway between the two ends">{formatHeat((low + high) / 2, stat.percent)}</span>
                )}
                <span className="heat-high" title="The largest value on the plate">
                  <MathNumber request={math(wellAt(high))}>{formatHeat(high, stat.percent)}</MathNumber>
                </span>
              </div>
            </div>
            <div className="heat-colours">
              <label className="heat-choice">
                <span>Colors</span>
                <select aria-label="Colors" value={scheme.key} onChange={(event) => heat.setColours({ scheme: event.target.value })}>
                  {HEAT_SCHEMES.map((row) => (
                    <option key={row.key} value={row.key}>
                      {row.label}
                    </option>
                  ))}
                </select>
              </label>
              <label className="heat-choice" title="Swap the colors of the smallest and largest values">
                <input type="checkbox" checked={state.reversed} onChange={(event) => heat.setColours({ reversed: event.target.checked })} />
                <span>Reverse</span>
              </label>
            </div>

            {picked ? (
              <div className="heat-picked">
                <h3>{picked.well ?? "No well"}</h3>
                <p className="clip" title={picked.name}>
                  {picked.name}
                </p>
                {holds.get(picked.sample)?.map((line) => <p key={line}>{line}</p>)}
                <p className="heat-number" title={picked.value === null ? undefined : "Click to see the math"}>
                  <MathNumber request={math(picked)}>{formatHeat(picked.value, stat.percent)}</MathNumber>
                </p>
                {picked.problem && <p className="heat-problem">{picked.problem}</p>}
                <button type="button" className="button" onClick={() => open(picked)}>
                  Open this sample
                </button>
              </div>
            ) : (
              <p className="heat-hint">Click a well to see its value, and the value to see its math. Double-click to open the sample.</p>
            )}

            {grid.doubled > 0 && (
              <p className="heat-warning">
                {plural(grid.doubled, "well is", "wells are")} named by more than one sample, so only the first is shown. Choose one plate or a group
                under Samples.
              </p>
            )}
            {grid.unplaced.length > 0 && (
              <p className="heat-warning">{plural(grid.unplaced.length, "sample names", "samples name")} no well and cannot be placed.</p>
            )}
            {problems > 0 && <p className="heat-warning">{plural(problems, "sample has", "samples have")} no value. Hover over a well to see why.</p>}
          </aside>
        </div>
      )}
    </main>
  );
}
