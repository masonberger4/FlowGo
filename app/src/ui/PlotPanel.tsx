import { useEffect, useMemo, useState } from "react";
import { decodeDensity, type DensityFrame } from "../engine/frame";
import { errorMessage, type Panel, type PanelParameter, type SampleRow } from "../engine/types";
import type { Probe } from "../plot/paint";
import { PlotSurface } from "../plot/PlotSurface";
import { useAppState, useStore } from "../state/store";

function parameterTitle(parameter: PanelParameter): string {
  return parameter.label && parameter.label !== parameter.name
    ? `${parameter.name} · ${parameter.label}`
    : parameter.name;
}

/** The parameters a first look at a sample starts with: scatter, area. */
export function defaultAxes(parameters: readonly PanelParameter[]): [number, number] {
  const find = (pattern: RegExp) => parameters.findIndex((parameter) => pattern.test(parameter.name));
  const x = find(/^FSC.*-A$/i) >= 0 ? find(/^FSC.*-A$/i) : find(/^FSC/i);
  const y = find(/^SSC.*-A$/i) >= 0 ? find(/^SSC.*-A$/i) : find(/^SSC/i);
  const first = x >= 0 ? x : 0;
  const second = y >= 0 && y !== first ? y : first === 0 ? Math.min(1, parameters.length - 1) : 0;
  return [first, second];
}

function readable(value: number | null): string {
  if (value === null) return "";
  const size = Math.abs(value);
  return value.toLocaleString("en-US", { maximumFractionDigits: size >= 100 ? 0 : size >= 1 ? 1 : 3 });
}

type Loaded =
  | { state: "idle" }
  | { state: "loading" }
  | { state: "ready"; frame: DensityFrame }
  | { state: "failed"; message: string };

function Plot({ sample }: { sample: SampleRow }) {
  const store = useStore();
  const [panel, setPanel] = useState<{ id: string; value: Panel } | null>(null);
  // The axes are remembered per panel, so stepping through a plate keeps them.
  const [axes, setAxes] = useState<Record<string, [number, number]>>({});
  const [loaded, setLoaded] = useState<Loaded>({ state: "idle" });
  const [probe, setProbe] = useState<Probe | null>(null);

  useEffect(() => {
    if (panel?.id === sample.panel) return;
    let stale = false;
    store.host
      .call<Panel>("panel.get", { id: sample.panel })
      .then((value) => {
        if (!stale) setPanel({ id: sample.panel, value });
      })
      .catch((error: unknown) => {
        if (!stale) setLoaded({ state: "failed", message: errorMessage(error) });
      });
    return () => {
      stale = true;
    };
  }, [store, sample.panel, panel?.id]);

  const parameters = panel?.id === sample.panel ? panel.value.parameters : null;
  const chosen = useMemo(
    () => (parameters === null ? null : (axes[sample.panel] ?? defaultAxes(parameters))),
    [parameters, axes, sample.panel],
  );
  const x = chosen?.[0];
  const y = chosen?.[1];

  useEffect(() => {
    if (x === undefined || y === undefined) return;
    if (sample.missing) {
      setLoaded({ state: "failed", message: `${sample.name} is no longer at ${sample.path}.` });
      return;
    }
    let stale = false;
    setLoaded((current) => (current.state === "ready" ? current : { state: "loading" }));
    store.host
      .frame("plot.density", { sample: sample.id, x, y, bins: 256 })
      .then((bytes) => {
        if (!stale) setLoaded({ state: "ready", frame: decodeDensity(bytes) });
      })
      .catch((error: unknown) => {
        if (!stale) setLoaded({ state: "failed", message: errorMessage(error) });
      })
      .finally(() => void store.refreshMemory());
    return () => {
      stale = true;
    };
  }, [store, sample.id, sample.missing, sample.name, sample.path, x, y]);

  const choose = (axis: 0 | 1, index: number) => {
    if (chosen === null) return;
    const next: [number, number] = axis === 0 ? [index, chosen[1]] : [chosen[0], index];
    setAxes((current) => ({ ...current, [sample.panel]: next }));
  };

  const frame = loaded.state === "ready" ? loaded.frame : null;

  return (
    <>
      <div className="plot-head">
        <div className="plot-title">
          <h2 className="clip">{sample.name}</h2>
          <span className="plot-sub">
            {[sample.well, sample.plate, `${sample.events.toLocaleString("en-US")} events`].filter(Boolean).join(" · ")}
          </span>
        </div>
        {parameters !== null && chosen !== null && (
          <div className="axes">
            {(["X", "Y"] as const).map((name, axis) => (
              <label key={name} className="axis-pick">
                <span>{name}</span>
                <select
                  aria-label={`${name} axis parameter`}
                  value={chosen[axis]}
                  onChange={(event) => choose(axis as 0 | 1, Number(event.target.value))}
                >
                  {parameters.map((parameter, index) => (
                    <option key={parameter.name} value={index}>
                      {parameterTitle(parameter)}
                    </option>
                  ))}
                </select>
              </label>
            ))}
          </div>
        )}
      </div>
      <div className="plot-body">
        <PlotSurface
          frame={frame}
          onProbe={setProbe}
          label={frame ? `Density plot of ${frame.header.x.name} against ${frame.header.y.name}` : "Plot"}
        />
        {loaded.state === "loading" && <div className="plot-note">Reading events…</div>}
        {loaded.state === "failed" && <div className="plot-note failed">{loaded.message}</div>}
      </div>
      <div className="plot-foot">
        {frame !== null && probe !== null ? (
          <span className="tabular" data-testid="probe">
            {frame.header.x.name} {readable(probe.x)} · {frame.header.y.name} {readable(probe.y)} ·{" "}
            {probe.count.toLocaleString("en-US")} {probe.count === 1 ? "event" : "events"} in this bin
          </span>
        ) : frame !== null ? (
          <span>
            Density, linear axes over the full range. {frame.header.shown.toLocaleString("en-US")} events drawn.
          </span>
        ) : (
          <span />
        )}
      </div>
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
