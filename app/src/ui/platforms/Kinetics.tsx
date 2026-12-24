import { useEffect, useRef, useState } from "react";
import "../../styles/cellcycle.css";
import "../../styles/platforms.css";
import {
  kineticsStore,
  usesThreshold,
  type KineticsResult,
  type KineticsSmoothing,
  type KineticsStatistic,
} from "../../state/kinetics";
import { eventsMath, type MathRequest } from "../../state/math";
import { usePlatformState } from "../../state/platformStore";
import { useAppState, useStore } from "../../state/store";
import { CloseIcon } from "../icons";
import { useEscape } from "../keys";
import { MathNumber } from "../math/MathNumber";

const number = (value: number, digits = 0) =>
  value.toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits });

const STATISTICS: { value: KineticsStatistic; label: string }[] = [
  { value: "median", label: "Median" },
  { value: "mean", label: "Mean" },
  { value: "geometric_mean", label: "Geometric mean" },
  { value: "percentile", label: "Percentile" },
  { value: "percent_over_threshold", label: "% over threshold" },
];

const SMOOTHING: { value: KineticsSmoothing; label: string }[] = [
  { value: "none", label: "None" },
  { value: "moving_average", label: "Moving average" },
  { value: "gaussian", label: "Gaussian" },
];

const PAD = { left: 52, right: 10, top: 10, bottom: 22 };

/** The curve against time, with the marked ranges shaded. Dragging across it marks a new range. */
function KineticsChart(props: {
  result: KineticsResult;
  ranges: [number, number][];
  onRange: (range: [number, number]) => void;
}) {
  const { result, ranges, onRange } = props;
  const canvas = useRef<HTMLCanvasElement>(null);
  const [drag, setDrag] = useState<[number, number] | null>(null);

  const timeAt = (clientX: number): number => {
    const element = canvas.current;
    if (!element) return 0;
    const box = element.getBoundingClientRect();
    const plotW = box.width - PAD.left - PAD.right;
    const f = Math.min(1, Math.max(0, (clientX - box.left - PAD.left) / plotW));
    return result.span[0] + f * (result.span[1] - result.span[0]);
  };

  useEffect(() => {
    const element = canvas.current;
    const context = element?.getContext("2d");
    if (!element || !context) return;
    const ratio = window.devicePixelRatio || 1;
    const width = element.clientWidth;
    const height = element.clientHeight;
    element.width = Math.round(width * ratio);
    element.height = Math.round(height * ratio);
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    context.clearRect(0, 0, width, height);
    const style = getComputedStyle(element);
    const color = (name: string) => style.getPropertyValue(name).trim();

    const shown = result.values.filter((v): v is number => v !== null);
    const lo = Math.min(0, ...shown);
    const hi = Math.max(lo + 1, ...shown) * 1.05;
    const [t0, t1] = result.span;
    const plotW = width - PAD.left - PAD.right;
    const plotH = height - PAD.top - PAD.bottom;
    const x = (t: number) => PAD.left + ((t - t0) / (t1 - t0 || 1)) * plotW;
    const y = (v: number) => PAD.top + plotH - ((v - lo) / (hi - lo)) * plotH;

    context.fillStyle = color("--kn-range");
    for (const [a, b] of drag ? [...ranges, drag] : ranges) {
      context.fillRect(x(Math.min(a, b)), PAD.top, Math.abs(x(b) - x(a)), plotH);
    }
    if (result.threshold !== null && result.threshold >= lo && result.threshold <= hi) {
      context.fillStyle = color("--kn-threshold");
      context.fillRect(PAD.left, y(result.threshold), plotW, 1);
    }

    const bins = result.values.length;
    const centre = (i: number) => t0 + ((i + 0.5) * (t1 - t0)) / bins;
    context.beginPath();
    let pen = false;
    result.values.forEach((v, i) => {
      if (v === null) {
        pen = false;
        return;
      }
      if (pen) context.lineTo(x(centre(i)), y(v));
      else context.moveTo(x(centre(i)), y(v));
      pen = true;
    });
    context.strokeStyle = color("--kn-line");
    context.lineWidth = 1.75;
    context.stroke();

    context.fillStyle = color("--plot-ink");
    context.font = `11px ${color("--font") || "sans-serif"}`;
    context.textBaseline = "top";
    context.textAlign = "left";
    context.fillText(number(t0, 1), PAD.left, PAD.top + plotH + 6);
    context.textAlign = "right";
    context.fillText(number(t1, 1), PAD.left + plotW, PAD.top + plotH + 6);
    context.textBaseline = "middle";
    context.fillText(number(hi / 1.05, hi < 10 ? 2 : 0), PAD.left - 6, y(hi / 1.05));
    context.fillText(number(lo, lo !== 0 && Math.abs(lo) < 10 ? 2 : 0), PAD.left - 6, y(lo));
  }, [result, ranges, drag]);

  return (
    <canvas
      ref={canvas}
      className="cc-chart kn-chart"
      role="img"
      aria-label="Kinetics curve against time"
      title="Drag across the curve to mark a time range"
      onPointerDown={(event) => {
        event.currentTarget.setPointerCapture(event.pointerId);
        const t = timeAt(event.clientX);
        setDrag([t, t]);
      }}
      onPointerMove={(event) => {
        if (drag) setDrag([drag[0], timeAt(event.clientX)]);
      }}
      onPointerUp={(event) => {
        if (!drag) return;
        const end = timeAt(event.clientX);
        setDrag(null);
        const [a, b] = [Math.min(drag[0], end), Math.max(drag[0], end)];
        if (b - a > (result.span[1] - result.span[0]) / 200) onRange([a, b]);
      }}
    />
  );
}

function Ranges(props: {
  result: KineticsResult;
  analysis: Record<string, unknown>;
  onRemove: (i: number) => void;
  baseline: boolean;
}) {
  const { result, analysis, onRemove, baseline } = props;
  const math = (of: string, range = 0): MathRequest => ({ command: "math.kinetics", args: { ...analysis, number: of, range } });
  const unit = result.time_name ? "s" : "event";
  return (
    <div className="cc-results kn-results">
      {baseline && result.ranges.length === 0 && (
        <p className="kn-wait" role="status">
          Drag across the curve before stimulation to mark the baseline. The threshold is taken from it; the median is shown until then.
        </p>
      )}
      {result.ranges.length === 0 ? (
        !baseline && <p className="cc-note">Drag across the curve to mark a time range and see its statistics.</p>
      ) : (
        <table className="cc-table kn-table" aria-label="Time ranges">
          <thead>
            <tr>
              <th>Range</th>
              <th>Start t</th>
              <th>End t</th>
              <th>Peak t</th>
              <th>Peak</th>
              <th>Mean Y</th>
              <th>Slope</th>
              <th>AUC</th>
              <th>dt</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {result.ranges.map((r, i) => (
              <tr key={i}>
                <th>
                  {i + 1}
                  {i === 0 && baseline ? " (baseline)" : ""}
                </th>
                {r === null ? (
                  <td colSpan={8}>No point of the curve in this range</td>
                ) : (
                  <>
                    <td>{number(r.start_t, 2)}</td>
                    <td>{number(r.end_t, 2)}</td>
                    <td>
                      <MathNumber request={math("peak_t", i)}>{number(r.peak_t, 2)}</MathNumber>
                    </td>
                    <td>
                      <MathNumber request={math("peak", i)}>{number(r.peak, 2)}</MathNumber>
                    </td>
                    <td>
                      <MathNumber request={math("mean_y", i)}>{number(r.mean_y, 2)}</MathNumber>
                    </td>
                    <td>
                      <MathNumber request={math("slope", i)}>{number(r.slope, 3)}</MathNumber>
                    </td>
                    <td>
                      <MathNumber request={math("auc", i)}>{number(r.auc, 1)}</MathNumber>
                    </td>
                    <td>
                      <MathNumber request={math("dt", i)}>{number(r.dt, 2)}</MathNumber>
                    </td>
                  </>
                )}
                <td>
                  <button type="button" className="kn-remove" aria-label={`Remove range ${i + 1}`} onClick={() => onRemove(i)}>
                    ×
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <dl className="cc-facts">
        <div>
          <dt>Events</dt>
          <dd>
            <MathNumber request={eventsMath(analysis)}>{number(result.events)}</MathNumber>
          </dd>
        </div>
        <div>
          <dt>Time</dt>
          <dd>{result.time_name ? `${result.time_name} (${unit})` : "Event number"}</dd>
        </div>
        {result.threshold !== null && (
          <div>
            <dt>Threshold</dt>
            <dd>
              <MathNumber request={math("threshold")}>{number(result.threshold, 2)}</MathNumber>
            </dd>
          </div>
        )}
      </dl>
    </div>
  );
}

/** Kinetics of a population, over the workbench. */
export function Kinetics() {
  const store = useStore();
  const platform = kineticsStore(store);
  const state = usePlatformState(platform);
  const { workspace } = useAppState();

  useEffect(() => {
    platform.reset();
  }, [platform, workspace.path]);

  useEscape(state.open, platform.hide);

  if (!state.open) return null;
  const { result, settings } = state;
  const threshold = usesThreshold(settings);

  return (
    <div className="fj-veil">
      <div className="fj-sheet cc-sheet kn-sheet" role="dialog" aria-modal="true" aria-label="Kinetics">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">Kinetics</span>
            <h2 title={`${state.sampleName} / ${state.populationName}`}>
              {state.populationName} <span className="cc-of">of {state.sampleName}</span>
            </h2>
          </div>
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={platform.hide}>
            <CloseIcon />
          </button>
        </header>

        <div className="cc-bar">
          <label>
            Y parameter
            <select value={settings.parameter ?? ""} onChange={(event) => void platform.change({ parameter: Number(event.target.value) })}>
              {state.parameters.map((row) => (
                <option key={row.index} value={row.index}>
                  {row.label ? `${row.name} : ${row.label}` : row.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Statistic
            <select
              value={settings.statistic}
              onChange={(event) => void platform.change({ statistic: event.target.value as KineticsStatistic })}
            >
              {STATISTICS.map((s) => (
                <option key={s.value} value={s.value}>
                  {s.label}
                </option>
              ))}
            </select>
          </label>
          {settings.statistic === "percentile" && (
            <label>
              Percentile
              <input
                type="number"
                className="cc-ratio"
                aria-label="Percentile"
                min={0}
                max={100}
                value={settings.percentile}
                onChange={(event) => {
                  const p = Number(event.target.value);
                  if (Number.isFinite(p) && p >= 0 && p <= 100) void platform.change({ percentile: p });
                }}
              />
            </label>
          )}
          {settings.statistic !== "percent_over_threshold" && (
            <label className="cc-check">
              <input
                type="checkbox"
                checked={settings.overThresholdOnly}
                onChange={(event) => void platform.change({ overThresholdOnly: event.target.checked })}
              />
              Only cells over threshold
            </label>
          )}
          {threshold && (
            <label title="The threshold is this percentile of the events in the first range, the baseline">
              Threshold percentile
              <input
                type="number"
                className="cc-ratio"
                aria-label="Threshold percentile"
                min={0}
                max={100}
                value={settings.thresholdPercentile}
                onChange={(event) => {
                  const p = Number(event.target.value);
                  if (Number.isFinite(p) && p >= 0 && p <= 100) void platform.change({ thresholdPercentile: p });
                }}
              />
            </label>
          )}
          <label>
            Smoothing
            <select
              value={settings.smoothing}
              onChange={(event) => void platform.change({ smoothing: event.target.value as KineticsSmoothing })}
            >
              {SMOOTHING.map((s) => (
                <option key={s.value} value={s.value}>
                  {s.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            Time bins
            <select aria-label="Time bins" value={settings.bins} onChange={(event) => void platform.change({ bins: Number(event.target.value) })}>
              {[64, 128, 256, 512, 1024].map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </select>
          </label>
        </div>

        <div className="cc-body kn-body" aria-busy={state.loading}>
          {state.problem ? (
            <p className="cc-empty">{state.problem}</p>
          ) : result ? (
            <>
              <KineticsChart
                result={result}
                ranges={settings.ranges}
                onRange={(range) => void platform.change({ ranges: [...settings.ranges, range] })}
              />
              <Ranges
                result={result}
                analysis={state.analysis}
                baseline={threshold}
                onRemove={(i) => void platform.change({ ranges: settings.ranges.filter((_, at) => at !== i) })}
              />
            </>
          ) : (
            <p className="cc-empty">
              <span className="spinner" /> Working…
            </p>
          )}
        </div>
        <footer className="fj-foot">
          <span className="cc-note">
            Not yet compared with FlowJo's own kinetics numbers. Time is the time parameter times $TIMESTEP, in seconds.
          </span>
        </footer>
      </div>
    </div>
  );
}
