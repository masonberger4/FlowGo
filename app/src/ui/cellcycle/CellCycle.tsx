import { useEffect, useRef } from "react";
import "../../styles/cellcycle.css";
import {
  cellCycleStore,
  useCellCycleState,
  type CellCycleModel,
  type CellCyclePeak,
  type CellCycleResult,
} from "../../state/cellCycle";
import { eventsMath, type MathRequest } from "../../state/math";
import { useAppState, useStore } from "../../state/store";
import { CloseIcon } from "../icons";
import { useEscape } from "../keys";
import { MathNumber } from "../math/MathNumber";

const number = (value: number, digits = 0) =>
  value.toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits });

const MODELS: { value: CellCycleModel; label: string }[] = [
  { value: "watson", label: "Watson (pragmatic)" },
  { value: "dean_jett_fox", label: "Dean-Jett-Fox" },
];

/** The histogram with each phase's curve over it. */
function CellCycleChart({ result }: { result: CellCycleResult }) {
  const canvas = useRef<HTMLCanvasElement>(null);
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

    // Show the modelled part of the axis with a margin on each side.
    const bins = result.counts.length;
    const binWidth = (result.max - result.min) / bins;
    const [fitLo, fitHi] = result.fit_range;
    const margin = (fitHi - fitLo) * 0.15;
    const from = Math.max(0, Math.floor((fitLo - margin - result.min) / binWidth));
    const to = Math.min(bins, Math.ceil((fitHi + margin - result.min) / binWidth));
    const span = Math.max(1, to - from);
    const peak = Math.max(1, ...result.counts.slice(from, to));
    const pad = { left: 8, right: 8, top: 10, bottom: 22 };
    const plotW = width - pad.left - pad.right;
    const plotH = height - pad.top - pad.bottom;
    const x = (bin: number) => pad.left + ((bin - from) / span) * plotW;
    const y = (count: number) => pad.top + plotH - (Math.min(count, peak * 1.05) / (peak * 1.05)) * plotH;

    // Observed counts.
    context.fillStyle = color("--cc-observed");
    for (let bin = from; bin < to; bin++) {
      const top = y(result.counts[bin] ?? 0);
      context.fillRect(x(bin), top, Math.max(1, x(bin + 1) - x(bin)), pad.top + plotH - top);
    }

    const line = (values: (bin: number) => number, stroke: string, fill: string | null) => {
      context.beginPath();
      for (let bin = from; bin < to; bin++) {
        const px = x(bin + 0.5);
        const py = y(values(bin));
        if (bin === from) context.moveTo(px, py);
        else context.lineTo(px, py);
      }
      if (fill) {
        context.lineTo(x(to - 0.5), y(0));
        context.lineTo(x(from + 0.5), y(0));
        context.closePath();
        context.fillStyle = fill;
        context.fill();
      }
      context.strokeStyle = stroke;
      context.lineWidth = 1.75;
      context.stroke();
    };
    const at = (values: number[]) => (bin: number) => values[bin] ?? 0;
    line(at(result.curve_s), color("--cc-s"), color("--cc-s-fill"));
    line(at(result.curve_g1), color("--cc-g1"), null);
    line(at(result.curve_g2), color("--cc-g2"), null);
    line(
      (bin) => (result.curve_g1[bin] ?? 0) + (result.curve_s[bin] ?? 0) + (result.curve_g2[bin] ?? 0),
      color("--cc-model"),
      null,
    );

    // Axis: the ends of the view and the two peak means.
    context.fillStyle = color("--plot-ink");
    context.font = `11px ${color("--font") || "sans-serif"}`;
    context.textBaseline = "top";
    const value = (bin: number) => result.min + bin * binWidth;
    const label = (bin: number, text: string, align: CanvasTextAlign) => {
      context.textAlign = align;
      context.fillText(text, x(bin), pad.top + plotH + 6);
    };
    label(from, number(value(from)), "left");
    label(to, number(value(to)), "right");
    for (const mean of [result.g1.mean, result.g2.mean]) {
      const bin = (mean - result.min) / binWidth;
      context.fillRect(x(bin), pad.top + plotH, 1, 4);
      label(bin, number(mean), "center");
    }
  }, [result]);
  return <canvas ref={canvas} className="cc-chart" role="img" aria-label="DNA histogram with the fitted phases" />;
}

function Results({ result, analysis }: { result: CellCycleResult; analysis: Record<string, unknown> }) {
  const math = (of: string): MathRequest => ({ command: "math.cellcycle", args: { ...analysis, number: of } });
  const rows: { phase: string; id: string; percent: number; peak: CellCyclePeak | null }[] = [
    { phase: "G0/G1", id: "g1", percent: result.g1.percent, peak: result.g1 },
    { phase: "S", id: "s", percent: result.s_percent, peak: null },
    { phase: "G2/M", id: "g2", percent: result.g2.percent, peak: result.g2 },
  ];
  return (
    <div className="cc-results">
      <table className="cc-table" aria-label="Cell cycle phases">
        <thead>
          <tr>
            <th>Phase</th>
            <th>%</th>
            <th>Mean</th>
            <th>CV</th>
          </tr>
        </thead>
        <tbody>
          {rows.map(({ phase, id, percent, peak }) => (
            <tr key={phase} data-phase={phase}>
              <th>
                <span className={`cc-swatch cc-${id}`} />
                {phase}
              </th>
              <td>
                <MathNumber request={math(`${id}_percent`)}>{number(percent, 1)}</MathNumber>
              </td>
              <td>{peak && <MathNumber request={math(`${id}_mean`)}>{number(peak.mean)}</MathNumber>}</td>
              <td>{peak && <MathNumber request={math(`${id}_cv`)}>{number(peak.cv, 2)}</MathNumber>}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <dl className="cc-facts">
        <div>
          <dt>G2/G1</dt>
          <dd>
            <MathNumber request={math("ratio")}>{number(result.g2_g1_ratio, 3)}</MathNumber>
          </dd>
        </div>
        <div>
          <dt>RMSD</dt>
          <dd>
            <MathNumber request={math("rmsd")}>{number(result.rmsd, 2)}</MathNumber>
          </dd>
        </div>
        <div>
          <dt>Events</dt>
          <dd>
            <MathNumber request={eventsMath(analysis)}>{number(result.events)}</MathNumber>
          </dd>
        </div>
        <div>
          <dt>On scale</dt>
          <dd>
            <MathNumber request={math("on_scale")}>{number(result.on_scale)}</MathNumber>
          </dd>
        </div>
      </dl>
    </div>
  );
}

/** Cell cycle analysis of a population, over the workbench. */
export function CellCycle() {
  const store = useStore();
  const cycle = cellCycleStore(store);
  const state = useCellCycleState(cycle);
  const { workspace } = useAppState();

  // Another workspace has other samples: the window starts over.
  useEffect(() => {
    cycle.reset();
  }, [cycle, workspace.path]);

  useEscape(state.open, cycle.hide);

  if (!state.open) return null;
  const { result } = state;

  return (
    <div className="fj-veil">
      <div className="fj-sheet cc-sheet" role="dialog" aria-modal="true" aria-label="Cell cycle">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">Cell cycle</span>
            <h2 title={`${state.sampleName} / ${state.populationName}`}>
              {state.populationName} <span className="cc-of">of {state.sampleName}</span>
            </h2>
          </div>
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={cycle.hide}>
            <CloseIcon />
          </button>
        </header>

        <div className="cc-bar">
          <label>
            DNA parameter
            <select
              value={state.parameter ?? ""}
              onChange={(event) => void cycle.change({ parameter: Number(event.target.value), max: null })}
            >
              {state.parameters.map((row) => (
                <option key={row.index} value={row.index}>
                  {row.label ? `${row.name} : ${row.label}` : row.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Model
            <select value={state.model} onChange={(event) => void cycle.change({ model: event.target.value as CellCycleModel })}>
              {MODELS.map((model) => (
                <option key={model.value} value={model.value}>
                  {model.label}
                </option>
              ))}
            </select>
          </label>
          <label className="cc-check">
            <input type="checkbox" checked={state.equalCv} onChange={(event) => void cycle.change({ equalCv: event.target.checked })} />
            Same CV for G1 and G2
          </label>
          <label className="cc-check">
            <input
              type="checkbox"
              checked={state.ratio !== null}
              onChange={(event) => void cycle.change({ ratio: event.target.checked ? 2 : null })}
            />
            G2 = G1 ×
            <input
              type="number"
              className="cc-ratio"
              aria-label="G2 over G1"
              min={1.1}
              max={4}
              step={0.01}
              disabled={state.ratio === null}
              value={state.ratio ?? 2}
              onChange={(event) => {
                const ratio = Number(event.target.value);
                if (Number.isFinite(ratio) && ratio > 1) void cycle.change({ ratio });
              }}
            />
          </label>
          <label>
            Scale top
            <input
              type="number"
              className="cc-max"
              aria-label="Histogram scale top"
              placeholder="Range"
              value={state.max ?? ""}
              onChange={(event) => {
                const text = event.target.value.trim();
                const max = Number(text);
                if (text === "") void cycle.change({ max: null });
                else if (Number.isFinite(max) && max > 0) void cycle.change({ max });
              }}
            />
          </label>
        </div>

        <div className="cc-body" aria-busy={state.loading}>
          {state.problem ? (
            <p className="cc-empty">{state.problem}</p>
          ) : result ? (
            <>
              <CellCycleChart result={result} />
              <Results result={result} analysis={state.analysis} />
            </>
          ) : (
            <p className="cc-empty">
              <span className="spinner" /> Fitting…
            </p>
          )}
        </div>
        <footer className="fj-foot">
          <span className="cc-note">
            Not yet compared with FlowJo's own cell cycle numbers. Watson counts S phase cells under a peak with that peak.
          </span>
        </footer>
      </div>
    </div>
  );
}
