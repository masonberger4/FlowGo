import "../plot/plot.css";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { decodePlot, type PlotFrame } from "../engine/frame";
import {
  type AutoPreview,
  errorMessage,
  type LineColumns,
  type SampleRow,
  type ScaleRow,
  type ScaleSpec,
} from "../engine/types";
import { AutoPlate } from "../plot/AutoPlate";
import { AxisPicker } from "../plot/AxisPicker";
import { chosenAxes, scaleName } from "../plot/axes";
import { GateNamer } from "../plot/GateNamer";
import { ToolIcon } from "../plot/icons";
import type { HistogramY, PlotKind, Probe } from "../plot/paint";
import { PlotSurface, type Tool } from "../plot/PlotSurface";
import { ScaleEditor } from "../plot/ScaleEditor";
import { editsOf, freshName, type PlotAxes, type PlotGate, plotGates, type Shape, shapeOf, specOf } from "../plot/shapes";
import { parameterSections, stainOf } from "../state/markers";
import { plateMapStore } from "../state/platemap";
import { type PlotMode, type TileSize, useAppState, useStore } from "../state/store";
import { childrenOf, lineage, pathOf } from "../state/tree";
import { CompareLegend, CompareSelect, useControl } from "./Compare";
import { TOOLS } from "./gateTools";
import { plainKey } from "./keys";
import { MovedGate, useMovedGate } from "./MovedGate";
import { GatingPath, WellPlots } from "./MultiPlots";

function parameterTitle(parameter: { name: string; label?: string }): string {
  return parameter.label && parameter.label !== parameter.name
    ? `${parameter.name} · ${parameter.label}`
    : parameter.name;
}

function readable(value: number): string {
  const size = Math.abs(value);
  return value.toLocaleString("en-US", { maximumFractionDigits: size >= 100 ? 0 : size >= 1 ? 1 : 3 });
}

/** The plot types. The first three are pictures of the same grid of counts. */
const KINDS: { kind: PlotKind; name: string }[] = [
  { kind: "density", name: "Density" },
  { kind: "dot", name: "Dot" },
  { kind: "contour", name: "Contour" },
  { kind: "histogram", name: "Histogram" },
];

/** What the y axis of a histogram can show. */
const HEIGHTS: { value: HistogramY; title: string }[] = [
  { value: "count", title: "Count" },
  { value: "peak", title: "% of peak" },
];

const HEIGHT_SECTIONS = [{ choices: HEIGHTS }];

/** One plot, or several at once. */
const MODES: { mode: PlotMode; name: string; hint: string }[] = [
  { mode: "one", name: "One plot", hint: "One plot, to draw and change gates on" },
  { mode: "path", name: "Gating path", hint: "Every gate on the way to the population picked in the gating tree" },
  { mode: "wells", name: "All wells", hint: "This plot for every sample of the plate" },
];

const TILES: { size: TileSize; name: string }[] = [
  { size: "fit", name: "Fit" },
  { size: "small", name: "Small" },
  { size: "medium", name: "Medium" },
  { size: "large", name: "Large" },
];

/** Whether a tool draws on this kind of plot. */
function toolFits(tool: Tool, kind: PlotKind): boolean {
  return tool === "select" || tool === "bisector" || (tool === "range") === (kind === "histogram");
}

type Loaded =
  | { state: "idle" }
  | { state: "loading" }
  /** `ms` is how long the engine and the way here took. */
  | { state: "ready"; frame: PlotFrame; ms: number }
  | { state: "failed"; message: string };

function Plot({ sample }: { sample: SampleRow }) {
  const store = useStore();
  const { workspace, view, picked, tree, samples, busy, plot } = useAppState();
  const { axes, kind, histogramY, mode } = plot;
  // What can go on an axis: the file's parameters, then the compensated or
  // unmixed ones of the sample's matrix. The list is the sample's own.
  const [listed, setListed] = useState<{ sample: number; rows: ScaleRow[] } | null>(null);
  const [loaded, setLoaded] = useState<Loaded>({ state: "idle" });
  const [probe, setProbe] = useState<Probe | null>(null);
  const moved = useMovedGate();
  const [tool, setTool] = useState<Tool>("select");
  // A gate that has been drawn and waits for its name.
  const [pending, setPending] = useState<{ shape: Shape; anchor: { left: number; top: number } } | null>(null);
  // What a click on an axis title has opened: the list of what the axis (0
  // for x, 1 for y) can show, or from there the editor of its scale.
  const [opened, setOpened] = useState<{ axis: 0 | 1; what: "list" | "scale" } | null>(null);
  // The auto gate tool's outline around what is under the pointer, with what it holds.
  /** The point each automatic outline was asked for with, kept with the gate it becomes. */
  const askedAt = useRef(new WeakMap<Shape, [number, number]>());
  const [candidate, setCandidate] = useState<{ shape: Shape; inside: number; of: number } | null>(null);
  // The point to ask about next, whether a question is on its way, and the plot the answers are for.
  const seeking = useRef<{ next: [number, number] | null; over: boolean; busy: boolean; plot: string }>({
    next: null,
    over: false,
    busy: false,
    plot: "",
  });
  const [plating, setPlating] = useState(false);

  useEffect(() => {
    let stale = false;
    store.host
      .call<ScaleRow[]>("scales.list", { sample: sample.id })
      .then((rows) => {
        if (stale) return;
        store.plotted(sample.id, rows);
        setListed({ sample: sample.id, rows });
      })
      .catch((error: unknown) => {
        if (!stale) setLoaded({ state: "failed", message: errorMessage(error) });
      });
    return () => {
      stale = true;
    };
    // The revision is here because a matrix given to the sample adds parameters.
  }, [store, sample.id, workspace.revision]);

  // Until the sample's own list arrives, the last one stands in the pickers,
  // but nothing is asked of the engine with it.
  const parameters = listed?.rows ?? null;
  const known = listed !== null && listed.sample === sample.id;
  const chosen = useMemo(() => chosenAxes(parameters ?? [], axes[sample.panel]), [parameters, axes, sample.panel]);
  const x = known ? chosen?.[0] : undefined;
  const y = known ? chosen?.[1] : undefined;
  // Dot, density and contour are drawn from one grid; a histogram is its own request.
  const single = kind === "histogram";

  useEffect(() => {
    if (x === undefined || y === undefined) return;
    if (sample.missing) {
      setLoaded({ state: "failed", message: `${sample.name} is no longer at ${sample.path}.` });
      return;
    }
    let stale = false;
    setLoaded((current) => (current.state === "ready" ? current : { state: "loading" }));
    const started = performance.now();
    store.host
      .frame("plot.frame", single ? { sample: sample.id, x, population: view } : { sample: sample.id, x, y, population: view })
      .then((bytes) => {
        const frame = decodePlot(bytes);
        if (!stale) setLoaded({ state: "ready", frame, ms: performance.now() - started });
      })
      .catch((error: unknown) => {
        if (!stale) setLoaded({ state: "failed", message: errorMessage(error) });
      })
      .finally(() => void store.refreshMemory());
    return () => {
      stale = true;
    };
    // The revision is here so that an undone or changed scale or gate is drawn.
  }, [store, sample.id, sample.missing, sample.name, sample.path, x, y, single, view, workspace.revision]);

  // A drawing does not outlive the plot it was made on.
  useEffect(() => setPending(null), [sample.id, x, y, single, view]);

  const choose = (axis: 0 | 1, index: number) => {
    if (chosen === null || parameters === null) return;
    const name = (at: number) => parameters.find((row) => row.index === at)?.name ?? "";
    const next: [string, string] = axis === 0 ? [name(index), name(chosen[1])] : [name(chosen[0]), name(index)];
    store.setAxes(sample.panel, next);
  };

  const chooseMode = (next: PlotMode) => {
    store.setPlot({ mode: next });
    setPending(null);
    setOpened(null);
    setPlating(false);
    setTool("select");
  };

  const chooseKind = (next: PlotKind) => {
    store.setPlot({ kind: next });
    setOpened(null);
  };

  // The plot type also changes from the gating tree: what does not fit the new one is put away.
  useEffect(() => {
    setTool((current) => (toolFits(current, kind) ? current : "select"));
    if (kind === "histogram") setOpened((current) => (current?.axis === 1 ? null : current));
  }, [kind]);

  const frame = loaded.state === "ready" ? loaded.frame : null;
  const header = frame?.header ?? null;
  const control = useControl(sample, frame, mode === "one" && !sample.missing ? x : undefined, single ? null : y, view);
  const plotAxes = useMemo<PlotAxes | null>(
    () => (header === null ? null : { x: header.x, y: header.kind === "grid" ? header.y : null }),
    [header],
  );
  const populations = tree !== null && tree.sample === sample.id ? tree.populations : null;
  // Gates are drawn only on the plot of the population they are gated from.
  const current = header !== null && header.sample === sample.id && (header.population ?? null) === view;
  const gates = useMemo<PlotGate[]>(
    () => (populations === null || plotAxes === null || !current ? [] : plotGates(populations, view, plotAxes)),
    [populations, plotAxes, current, view],
  );
  const path = populations === null ? [] : lineage(populations, view);

  // An outline belongs to the plot it was found on and to the tool.
  const autoPlot = `${sample.id}|${x}|${y}|${view}|${workspace.revision}|${tool === "auto" && !single}`;
  useEffect(() => {
    seeking.current.plot = autoPlot;
    seeking.current.next = null;
    setCandidate(null);
  }, [autoPlot]);

  // Asks the engine for the outline under the pointer: one question at a
  // time, and always about the latest point.
  const point = (found: Probe | null) => {
    setProbe(found);
    if (tool !== "auto" || plotAxes === null || plotAxes.y === null || pending !== null) return;
    const state = seeking.current;
    if (found === null || found.y === null) {
      state.next = null;
      state.over = false;
      setCandidate(null);
      return;
    }
    state.next = [found.x, found.y];
    state.over = true;
    if (state.busy) return;
    state.busy = true;
    const axes = plotAxes;
    const asked = state.plot;
    void (async () => {
      try {
        while (state.next !== null && state.plot === asked) {
          const at = state.next;
          state.next = null;
          const preview = await store.host.call<AutoPreview>("gates.auto.preview", {
            sample: sample.id,
            parent: view,
            x: axes.x.index,
            y: (axes.y ?? axes.x).index,
            point: at,
          });
          if (state.plot !== asked) break;
          const shape = preview.gate === null ? null : (shapeOf(preview.gate, axes)?.shape ?? null);
          if (shape !== null) askedAt.current.set(shape, at);
          // An answer that comes after the pointer has left is dropped.
          if (state.over) setCandidate(shape === null ? null : { shape, inside: preview.inside, of: preview.of });
        }
      } catch {
        setCandidate(null);
      } finally {
        state.busy = false;
      }
    })();
  };

  const drawn = (shape: Shape, anchor: { left: number; top: number }) => {
    if (plotAxes === null) return;
    if (shape.type === "quadrant" || shape.type === "bisector") {
      // The four quadrants and the two halves name themselves.
      setTool("select");
      void store.addGate(specOf(shape, plotAxes));
    } else {
      setCandidate(null);
      setPending({ shape, anchor });
    }
  };

  const named = (name: string) => {
    if (pending === null || plotAxes === null) return;
    const gate = specOf(pending.shape, plotAxes);
    setPending(null);
    setTool("select");
    void store.addGate(gate, name, askedAt.current.get(pending.shape));
  };

  const suggestion = (): string => {
    if (plotAxes === null) return "";
    const base = plotAxes.y === null ? `${plotAxes.x.name} subset` : `${plotAxes.x.name}, ${plotAxes.y.name} subset`;
    const taken = populations === null ? [] : childrenOf(populations, view).map((population) => population.name);
    return freshName(base, taken);
  };

  const closeAxis = useCallback(() => setOpened(null), []);
  const sections = useMemo(
    () =>
      parameterSections(parameters ?? []).map((section) => ({
        title: section.title,
        folded: section.folded,
        choices: section.rows.map((row) => {
          const stain = stainOf(row);
          const title = parameterTitle(row);
          return stain === null ? { value: row.index, title } : { value: row.index, title, name: stain, detail: row.name };
        }),
      })),
    [parameters],
  );
  const axisOf = (side: 0 | 1) => (plotAxes === null ? null : side === 0 ? plotAxes.x : plotAxes.y);
  const toggleAxis = (axis: 0 | 1) => setOpened(opened?.axis === axis ? null : { axis, what: "list" });

  const axisPopup = () => {
    if (opened === null || chosen === null) return null;
    const side = opened.axis;
    const name = side === 0 ? "X" : "Y";
    const axis = axisOf(side);
    if (side === 1 && single) {
      return (
        <AxisPicker
          key="height"
          label="Histogram height"
          sections={HEIGHT_SECTIONS}
          chosen={histogramY}
          onChoose={(value) => {
            store.setPlot({ histogramY: value });
            setOpened(null);
          }}
          onClose={closeAxis}
        />
      );
    }
    if (opened.what === "scale" && axis !== null) {
      return (
        <ScaleEditor
          key={`scale ${name}`}
          side={name}
          axis={axis}
          onApply={(scale, all) => void store.setScale(axis.index, scale, all)}
          shown={`${sample.id}|${view}`}
          onFit={(type) =>
            store.host.call<ScaleSpec>("scales.fit", { sample: sample.id, parameter: axis.index, type, population: view })
          }
          onClose={closeAxis}
        />
      );
    }
    return (
      <AxisPicker
        key={`list ${name}`}
        label={`${name} axis parameter`}
        sections={sections}
        chosen={chosen[side]}
        searched
        onChoose={(index) => {
          choose(side, index);
          setOpened(null);
        }}
        onClose={closeAxis}
      >
        {axis !== null && (
          <div className="axis-scale">
            <span>Scale</span>
            <button
              type="button"
              className="scale-button"
              aria-label={`${name} axis scale`}
              title={`Change the ${name} axis scale`}
              onClick={() => setOpened({ axis: side, what: "scale" })}
            >
              {scaleName(axis)} ›
            </button>
          </div>
        )}
      </AxisPicker>
    );
  };
  const popup = axisPopup();
  const axisNames = useMemo<[string, string] | null>(() => {
    if (chosen === null || parameters === null) return null;
    const title = (index: number) => {
      const row = parameters.find((other) => other.index === index);
      return row === undefined ? "" : parameterTitle(row);
    };
    const height = HEIGHTS.find((entry) => entry.value === histogramY)?.title ?? "";
    return [title(chosen[0]), single ? height : title(chosen[1])];
  }, [chosen, parameters, single, histogramY]);
  const closePlate = useCallback(() => setPlating(false), []);
  // "The plate" is the samples recorded from the same plate with the same
  // parameters; a sample that names no plate stands for all of its panel.
  const plateSamples = useMemo(
    () =>
      samples
        .filter((other) => other.panel === sample.panel && other.plate === sample.plate && !other.missing)
        .map((other) => other.id),
    [samples, sample.panel, sample.plate],
  );
  const loadLines = useCallback(
    () => store.host.call<LineColumns>("gates.auto.lines", { samples: plateSamples }),
    [store, plateSamples],
  );
  const plateWhere = sample.plate === null ? "the samples with these parameters" : `plate ${sample.plate}`;
  const kindName = KINDS.find((entry) => entry.kind === (header?.kind === "histogram" ? "histogram" : kind))?.name ?? "";
  // On the gating path each gate says whether it is on a histogram.
  const kinds = mode === "path" ? KINDS.filter((entry) => entry.kind !== "histogram") : KINDS;
  const eventCount = `${sample.events.toLocaleString("en-US")} events`;
  const activeTool = TOOLS.find((entry) => entry.tool === tool);
  const toolReady = (entry: Tool) => frame !== null && toolFits(entry, single ? "histogram" : "density");

  // The letter of a tool picks it, as a click on its button does.
  useEffect(() => {
    if (mode !== "one") return;
    const onKey = (event: KeyboardEvent) => {
      const key = event.shiftKey ? null : plainKey(event)?.toUpperCase();
      const entry = TOOLS.find((one) => one.key === key);
      if (entry === undefined || !toolReady(entry.tool)) return;
      event.preventDefault();
      setTool(entry.tool);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  return (
    <>
      <div className="plot-head">
        <div className="plot-title" title={[sample.name, sample.well, sample.plate, eventCount].filter(Boolean).join(" · ")}>
          <h2 className="clip">{sample.name}</h2>
        </div>
        <nav className="plot-path" aria-label="Population shown">
          {mode === "path" ? null : path.length === 0 ? (
            <span className="here">All events</span>
          ) : (
            <>
              <button type="button" onClick={() => store.showPopulation(null)}>
                All events
              </button>
              {path.map((population, index) => (
                <span key={population.id} style={{ display: "contents" }}>
                  <span className="step">›</span>
                  {index === path.length - 1 ? (
                    <span className="here" aria-current="page">
                      {population.name}
                    </span>
                  ) : (
                    <button type="button" onClick={() => store.showPopulation(population.id)}>
                      {population.name}
                    </button>
                  )}
                </span>
              ))}
            </>
          )}
        </nav>
      </div>
      <div className="plot-tools">
        <select
          aria-label="Plots shown"
          title={MODES.find((entry) => entry.mode === mode)?.hint}
          value={mode}
          onChange={(event) => chooseMode(event.target.value as PlotMode)}
        >
          {MODES.map((entry) => (
            <option key={entry.mode} value={entry.mode}>
              {entry.name}
            </option>
          ))}
        </select>
        {mode === "one" ? (
          <>
            <div className="tool-group" role="radiogroup" aria-label="Gate tools">
              {TOOLS.map((entry) => (
                <button
                  key={entry.tool}
                  type="button"
                  role="radio"
                  className="tool keyed"
                  aria-checked={tool === entry.tool}
                  aria-label={entry.name}
                  aria-keyshortcuts={entry.key}
                  title={`${entry.name} (${entry.key}). ${entry.hint} Press ? for every shortcut.`}
                  disabled={!toolReady(entry.tool)}
                  onClick={() => setTool(entry.tool)}
                >
                  <ToolIcon tool={entry.tool} />
                  <span className="tool-key">{entry.key}</span>
                </button>
              ))}
            </div>
            <div className="auto-plate-anchor">
              <button
                type="button"
                className="tool"
                aria-label="Auto gate plate"
                aria-expanded={plating}
                aria-haspopup="dialog"
                title={`Place gates on ${plateWhere}, fitted to each sample's own events.`}
                disabled={parameters === null || !known || busy !== null}
                onClick={() => setPlating(!plating)}
              >
                Auto gate
              </button>
              {plating && parameters !== null && (
                <AutoPlate
                  parameters={parameters}
                  count={plateSamples.length}
                  where={plateWhere}
                  onClose={closePlate}
                  loadLines={loadLines}
                  onPlateMap={() => {
                    setPlating(false);
                    plateMapStore(store).show();
                  }}
                  onRun={(steps, cellLines) => {
                    setPlating(false);
                    void store.autoGatePlate(plateSamples, steps, cellLines);
                  }}
                />
              )}
            </div>
          </>
        ) : (
          <div className="tool-group" role="radiogroup" aria-label="Plot size">
            {TILES.filter((entry) => mode === "wells" || entry.size !== "fit").map((entry) => (
              <button
                key={entry.size}
                type="button"
                role="radio"
                className="tool"
                aria-checked={(mode === "path" && plot.tiles === "fit" ? "medium" : plot.tiles) === entry.size}
                title={entry.size === "fit" ? "The whole plate at once, without scrolling" : undefined}
                onClick={() => store.setPlot({ tiles: entry.size })}
              >
                {entry.name}
              </button>
            ))}
          </div>
        )}
        <select
          aria-label="Plot type"
          title="Plot type"
          value={mode === "path" ? plot.grid : kind}
          onChange={(event) => chooseKind(event.target.value as PlotKind)}
        >
          {kinds.map((entry) => (
            <option key={entry.kind} value={entry.kind}>
              {entry.name}
            </option>
          ))}
        </select>
        {mode === "one" && <CompareSelect sample={sample} />}
      </div>
      {mode === "path" && <GatingPath sample={sample} />}
      {mode === "wells" && chosen !== null && parameters !== null && (
        <WellPlots
          sample={sample}
          x={parameters.find((row) => row.index === chosen[0])?.name ?? ""}
          y={single ? null : (parameters.find((row) => row.index === chosen[1])?.name ?? "")}
          population={tree === null || view === null ? [] : pathOf(tree.populations, view)}
          titles={
            axisNames !== null && (
              <div className="axis-names">
                {(["X", "Y"] as const).map((name, index) => {
                  const side = index as 0 | 1;
                  return (
                    <div key={name} className="axis-title x">
                      <span>{name}</span>
                      <button
                        type="button"
                        aria-label={`${name} axis title: ${axisNames[side]}`}
                        aria-haspopup="dialog"
                        aria-expanded={opened?.axis === side}
                        title={`Change the parameter or the scale of the ${name} axis`}
                        onClick={() => toggleAxis(side)}
                      >
                        <span className="clip">{axisNames[side]}</span>
                        <span className="caret" aria-hidden="true">
                          ▾
                        </span>
                      </button>
                      {opened?.axis === side && popup}
                    </div>
                  );
                })}
              </div>
            )
          }
        />
      )}
      {mode === "one" && (
        <>
          <div className="plot-body" data-frame-ms={loaded.state === "ready" ? loaded.ms.toFixed(1) : undefined}>
            <PlotSurface
              frame={frame}
              behind={control?.frame}
              kind={kind}
              histogramY={histogramY}
              gates={gates}
              picked={picked}
              tool={toolFits(tool, header?.kind === "histogram" ? "histogram" : "density") ? tool : "select"}
              pending={pending?.shape ?? null}
              candidate={candidate?.shape ?? null}
              onProbe={point}
              onPick={(id) => store.pickPopulation(id)}
              onOpen={(id) => store.showPopulation(id)}
              onDrawn={drawn}
              onEdit={(gate, shape, nudge) =>
                plotAxes === null ? undefined : store.editGates(editsOf(gate, shape, plotAxes), nudge)
              }
              onRemove={(id) => void store.removeGates([id])}
              onAxisTitle={toggleAxis}
              axisNames={axisNames}
              axisPopup={opened === null || popup === null ? null : { axis: opened.axis, content: popup }}
              label={
                header === null
                  ? "Plot"
                  : header.kind === "grid"
                    ? `${kindName} plot of ${header.x.name} against ${header.y.name}`
                    : `Histogram of ${header.x.name}`
              }
            >
              {pending !== null && (
                <GateNamer
                  anchor={pending.anchor}
                  suggestion={suggestion()}
                  onName={named}
                  onCancel={() => setPending(null)}
                />
              )}
            </PlotSurface>
            {loaded.state === "loading" && <div className="plot-note">Reading events…</div>}
            {loaded.state === "failed" && <div className="plot-note failed">{loaded.message}</div>}
          </div>
          <div className="plot-foot">
            {moved !== null ? (
              <MovedGate {...moved} />
            ) : header !== null && probe !== null ? (
              <span className="tabular" data-testid="probe">
                {header.x.name} {readable(probe.x)}
                {header.kind === "grid" && probe.y !== null ? ` · ${header.y.name} ${readable(probe.y)}` : ""} ·{" "}
                {probe.count.toLocaleString("en-US")} {probe.count === 1 ? "event" : "events"} in this bin
              </span>
            ) : header !== null ? (
              <span>
                {header.shown.toLocaleString("en-US")} {header.shown === 1 ? "event" : "events"} · {header.x.name}{" "}
                {scaleName(header.x)}
                {header.kind === "grid" ? ` · ${header.y.name} ${scaleName(header.y)}` : ""}
              </span>
            ) : (
              <span />
            )}
            {moved !== null ? null : header !== null && tool === "auto" && candidate !== null ? (
              <span className="plot-hint" data-testid="auto-candidate">
                Click to keep: {candidate.inside.toLocaleString("en-US")} of {candidate.of.toLocaleString("en-US")} events
                {candidate.of > 0 ? ` (${((100 * candidate.inside) / candidate.of).toFixed(1)}%)` : ""}
              </span>
            ) : (
              header !== null && tool !== "select" && activeTool !== undefined && <span className="plot-hint">{activeTool.hint}</span>
            )}
            {control !== null && <CompareLegend sample={sample} control={control} />}
          </div>
        </>
      )}
    </>
  );
}

export function PlotPanel() {
  const { samples, focus } = useAppState();
  const sample = focus === null ? undefined : samples.find((candidate) => candidate.id === focus);
  return (
    <section className="plot-panel" aria-label="Plot">
      {sample === undefined ? (
        <div className="plot-empty">
          <p className="empty-title">{samples.length === 0 ? "Plots appear here" : "Select a sample to plot it"}</p>
          <p>
            {samples.length === 0
              ? "Add samples to the workspace, then select one."
              : "Click a sample in the list, or move through it with the arrow keys."}
          </p>
        </div>
      ) : (
        <Plot key={sample.panel} sample={sample} />
      )}
    </section>
  );
}
