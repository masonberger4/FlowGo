import "../styles/tiles.css";
import { type ReactNode, useMemo, useState } from "react";
import { decodePlot } from "../engine/frame";
import type { SampleRow, ScaleRow, TreeReply } from "../engine/types";
import { PlotTile, type TileContent } from "../plot/PlotTile";
import { type PlotAxes, plotGates } from "../plot/shapes";
import { gateSteps, wellGrid, wellOf } from "../plot/steps";
import type { PlotFrame } from "../engine/frame";
import { type TileSize, useAppState, useStore } from "../state/store";
import { findPath } from "../state/tree";
import { rowLetter } from "./heatmap/plate";

/** Of a plot with its axes written out, and of one of the many on a plate, in CSS pixels. */
const STEP_SIZES: Record<TileSize, number> = { small: 220, medium: 280, large: 380 };
const WELL_SIZES: Record<TileSize, number> = { small: 84, medium: 128, large: 200 };

const axesOf = ({ header }: PlotFrame): PlotAxes => ({ x: header.x, y: header.kind === "grid" ? header.y : null });

const events = (content: TileContent | null): string =>
  content === null ? "" : content.frame.header.shown.toLocaleString("en-US");

/** Each gate on the way to the picked population, in the order they were applied. */
export function GatingPath({ sample }: { sample: SampleRow }) {
  const store = useStore();
  const { tree, picked, view, plot } = useAppState();
  const own = tree !== null && tree.sample === sample.id ? tree : null;
  const steps = useMemo(() => (own === null ? [] : gateSteps(own.populations, picked ?? view)), [own, picked, view]);
  const size = STEP_SIZES[plot.tiles];

  if (own !== null && steps.length === 0) {
    return (
      <div className="plot-empty">
        <p className="empty-title">No gates yet</p>
        <p>Draw a gate in One plot, and each step of the gating shows here.</p>
        <div className="empty-actions">
          <button type="button" className="button primary" onClick={() => store.setPlot({ mode: "one" })}>
            Go to One plot
          </button>
        </div>
      </div>
    );
  }
  return (
    <>
      <div className="plot-tiles" role="group" aria-label="Gating path">
        <div className="tile-flow">
          {steps.map(({ row, from, axes, gates }) => {
            const source = from === null ? "All events" : (own?.populations.find((other) => other.id === from)?.name ?? "");
            return (
              <PlotTile
                key={row?.id ?? "next"}
                request={[sample.id, own?.revision, from, axes?.x, axes?.y, gates.join(",")].join("|")}
                load={
                  own === null || axes === null
                    ? null
                    : async () => {
                        const bytes = await store.host.frame("plot.frame", {
                          sample: sample.id,
                          x: axes.x,
                          ...(axes.y === null ? {} : { y: axes.y }),
                          population: from,
                          bins: 256,
                        });
                        const frame = decodePlot(bytes);
                        const drawn = plotGates(own.populations, from, axesOf(frame));
                        return { frame, gates: drawn.filter((gate) => gate.parts.some((part) => gates.includes(part.id))) };
                      }
                }
                note="This population is made from others, not by a gate on a plot."
                kind={plot.grid}
                histogramY={plot.histogramY}
                width={size}
                height={Math.round(size * 0.94)}
                caption={row === null ? `Inside ${source}` : `${source} › ${row.name}`}
                detail={events}
                title={`Open ${row === null ? source : row.name}`}
                onOpen={() => {
                  if (row === null) store.showPopulation(from);
                  else store.showGate(row.id);
                  store.setPlot({ mode: "one" });
                }}
                onQuiet={() => void store.refreshMemory()}
              />
            );
          })}
        </div>
      </div>
      <div className="plot-foot">
        <span>Pick a population in the gating tree to see its steps. Click a plot to open it.</span>
      </div>
    </>
  );
}

/** The same plot, on the same parameters and population, for every well. */
export function WellPlots({
  sample,
  x,
  y,
  population,
  titles,
}: {
  sample: SampleRow;
  x: string;
  y: string | null;
  population: string[];
  /** The axis titles, which the small plots have no room for. */
  titles: ReactNode;
}) {
  const store = useStore();
  const { samples, selected, workspace, plot } = useAppState();
  const [scope, setScope] = useState<"plate" | "selected">(() => (selected.size > 1 ? "selected" : "plate"));
  const chosen = scope === "selected" && selected.size > 1 ? "selected" : "plate";
  const shown = useMemo(
    () =>
      samples.filter((other) =>
        chosen === "selected" ? selected.has(other.id) : other.panel === sample.panel && other.plate === sample.plate,
      ),
    [samples, selected, chosen, sample.panel, sample.plate],
  );
  const grid = useMemo(() => {
    const plates = new Set(shown.map((other) => other.plate));
    return plates.size > 1 ? null : wellGrid(shown);
  }, [shown]);
  const size = WELL_SIZES[plot.tiles];
  const where = population.length === 0 ? "All events" : population.join(" › ");

  const tile = (other: SampleRow, place?: { row: number; column: number }) => (
    <PlotTile
      key={other.id}
      request={JSON.stringify([workspace.path, workspace.revision, other.id, x, y, population])}
      load={other.missing ? null : () => wellPlot(other)}
      note="File not found."
      kind={plot.kind}
      histogramY={plot.histogramY}
      width={size}
      height={size}
      compact
      caption={(place === undefined ? null : wellOf(other)) ?? other.name}
      detail={events}
      title={[other.name, other.well, other.plate].filter(Boolean).join(" · ")}
      current={other.id === sample.id}
      style={place === undefined ? undefined : { gridRow: place.row + 2, gridColumn: place.column + 2 }}
      onOpen={() => store.openSample(other.id)}
      onQuiet={() => void store.refreshMemory()}
    />
  );

  /** Parameters and populations are found by name, since each sample numbers its own. */
  const wellPlot = async (other: SampleRow): Promise<TileContent> => {
    const [rows, tree] = await Promise.all([
      store.host.call<ScaleRow[]>("scales.list", { sample: other.id }),
      store.host.call<TreeReply>("gates.tree", { sample: other.id }),
    ]);
    const index = (name: string): number => {
      const found = rows.find((row) => row.name === name);
      if (found === undefined) throw new Error(`No ${name} here.`);
      return found.index;
    };
    const from = findPath(tree.populations, population);
    if (from === null && population.length > 0) throw new Error(`No ${population[population.length - 1]} here.`);
    const frame = decodePlot(
      await store.host.frame("plot.frame", {
        sample: other.id,
        x: index(x),
        ...(y === null ? {} : { y: index(y) }),
        population: from,
        bins: 128,
      }),
    );
    return { frame, gates: plotGates(tree.populations, from, axesOf(frame)) };
  };

  return (
    <>
      <div className="plot-tiles" role="group" aria-label="Plots of every well">
        {grid === null ? (
          <div className="tile-flow">{shown.map((other) => tile(other))}</div>
        ) : (
          <div className="tile-plate" style={{ gridTemplateColumns: `auto repeat(${grid.columns}, ${size + 2}px)` }}>
            {Array.from({ length: grid.columns }, (_, column) => (
              <span key={column} className="tile-column" style={{ gridRow: 1, gridColumn: column + 2 }}>
                {grid.column + column + 1}
              </span>
            ))}
            {Array.from({ length: grid.rows }, (_, row) => (
              <span key={row} className="tile-row" style={{ gridRow: row + 2, gridColumn: 1 }}>
                {rowLetter(grid.row + row)}
              </span>
            ))}
            {grid.placed.map((entry) =>
              tile(entry.sample, { row: entry.row - grid.row, column: entry.column - grid.column }),
            )}
          </div>
        )}
      </div>
      {titles}
      <div className="plot-foot">
        {selected.size > 1 && (
          <select aria-label="Samples shown" value={chosen} onChange={(event) => setScope(event.target.value as typeof scope)}>
            <option value="plate">{sample.plate === null ? "All samples like this one" : `Plate ${sample.plate}`}</option>
            <option value="selected">Selected samples</option>
          </select>
        )}
        <span>
          {shown.length.toLocaleString("en-US")} {shown.length === 1 ? "sample" : "samples"} · {where}
        </span>
        <span className="plot-hint">Click a plot to open it.</span>
      </div>
    </>
  );
}
