import { useEffect, useRef } from "react";
import "../../styles/cellcycle.css";
import "../../styles/platforms.css";
import { eventsMath, type MathRequest } from "../../state/math";
import { usePlatformState } from "../../state/platformStore";
import { proliferationStore, type ProliferationResult } from "../../state/proliferation";
import { useAppState, useStore } from "../../state/store";
import { CloseIcon } from "../icons";
import { useEscape } from "../keys";
import { MathNumber } from "../math/MathNumber";

const number = (value: number, digits = 0) =>
  value.toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits });
const maybe = (value: number | null, digits: number) => (value === null ? "–" : number(value, digits));

/** The color of generation `i`, from the sheet's palette. */
const generationColor = (style: CSSStyleDeclaration, i: number) =>
  style.getPropertyValue(`--pf-gen-${i % 6}`).trim() || "#257de0";

/** The histogram of log fluorescence with each generation's peak over it. */
function ProliferationChart({ result }: { result: ProliferationResult }) {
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

    const bins = result.counts.length;
    const peak = Math.max(1, ...result.counts);
    const pad = { left: 8, right: 8, top: 10, bottom: 22 };
    const plotW = width - pad.left - pad.right;
    const plotH = height - pad.top - pad.bottom;
    const x = (bin: number) => pad.left + (bin / bins) * plotW;
    const y = (count: number) => pad.top + plotH - (Math.min(count, peak * 1.05) / (peak * 1.05)) * plotH;

    context.fillStyle = color("--cc-observed");
    for (let bin = 0; bin < bins; bin++) {
      const top = y(result.counts[bin] ?? 0);
      context.fillRect(x(bin), top, Math.max(1, x(bin + 1) - x(bin)), pad.top + plotH - top);
    }
    const line = (values: (bin: number) => number, stroke: string, width: number) => {
      context.beginPath();
      for (let bin = 0; bin < bins; bin++) {
        const px = x(bin + 0.5);
        const py = y(values(bin));
        if (bin === 0) context.moveTo(px, py);
        else context.lineTo(px, py);
      }
      context.strokeStyle = stroke;
      context.lineWidth = width;
      context.stroke();
    };
    result.curves.forEach((curve, i) => line((bin) => curve[bin] ?? 0, generationColor(style, i), 1.5));
    line((bin) => result.curves.reduce((sum, curve) => sum + (curve[bin] ?? 0), 0), color("--cc-model"), 1.75);

    // Axis: a tick at each decade.
    context.fillStyle = color("--plot-ink");
    context.font = `11px ${color("--font") || "sans-serif"}`;
    context.textBaseline = "top";
    context.textAlign = "center";
    const span = result.log_max - result.log_min;
    for (let decade = Math.ceil(result.log_min); decade <= Math.floor(result.log_max); decade++) {
      const px = pad.left + ((decade - result.log_min) / span) * plotW;
      context.fillRect(px, pad.top + plotH, 1, 4);
      context.fillText(`10${superscript(decade)}`, px, pad.top + plotH + 6);
    }
  }, [result]);
  return <canvas ref={canvas} className="cc-chart" role="img" aria-label="Dye histogram with the fitted generations" />;
}

const SUPERSCRIPT = "⁰¹²³⁴⁵⁶⁷⁸⁹";
function superscript(n: number): string {
  return `${n < 0 ? "⁻" : ""}${String(Math.abs(n))
    .split("")
    .map((d) => SUPERSCRIPT[Number(d)])
    .join("")}`;
}

function Results({ result, analysis }: { result: ProliferationResult; analysis: Record<string, unknown> }) {
  const math = (of: string, generation?: number): MathRequest => ({
    command: "math.proliferation",
    args: { ...analysis, number: of, ...(generation === undefined ? {} : { generation }) },
  });
  const facts: [string, string, MathRequest][] = [
    ["Division index", number(result.division_index, 3), math("division_index")],
    ["Proliferation index", maybe(result.proliferation_index, 3), math("proliferation_index")],
    ["% divided", number(result.percent_divided, 1), math("percent_divided")],
    ["Expansion index", number(result.expansion_index, 3), math("expansion_index")],
    ["Replication index", maybe(result.replication_index, 3), math("replication_index")],
    ["Peak ratio", number(result.ratio, 3), math("ratio")],
    ["CV", number(result.cv, 1), math("cv")],
    ["RMSD", number(result.rmsd, 2), math("rmsd")],
    ["Events", number(result.events), eventsMath(analysis)],
    ["On scale", number(result.on_scale), math("on_scale")],
  ];
  return (
    <div className="cc-results">
      <table className="cc-table" aria-label="Generations">
        <thead>
          <tr>
            <th>Generation</th>
            <th>%</th>
            <th>Count</th>
            <th>Peak</th>
          </tr>
        </thead>
        <tbody>
          {result.generations.map((g) => (
            <tr key={g.index}>
              <th>
                <span className="cc-swatch pf-swatch" data-gen={g.index % 6} />
                {g.index}
              </th>
              <td>
                <MathNumber request={math("percent", g.index)}>{number(g.percent, 1)}</MathNumber>
              </td>
              <td>
                <MathNumber request={math("count", g.index)}>{number(g.count)}</MathNumber>
              </td>
              <td>
                <MathNumber request={math("mean", g.index)}>{number(g.mean)}</MathNumber>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <dl className="cc-facts pf-facts" aria-label="Proliferation statistics">
        {facts.map(([name, value, request]) => (
          <div key={name}>
            <dt>{name}</dt>
            <dd>
              <MathNumber request={request}>{value}</MathNumber>
            </dd>
          </div>
        ))}
      </dl>
    </div>
  );
}

/** A number setting that is either fitted (unchecked) or fixed at the value typed. */
function Fixed(props: {
  label: string;
  value: number | null;
  fallback: number;
  min: number;
  max: number;
  step: number;
  onChange: (value: number | null) => void;
}) {
  return (
    <label className="cc-check">
      <input
        type="checkbox"
        aria-label={`Fix ${props.label}`}
        checked={props.value !== null}
        onChange={(event) => props.onChange(event.target.checked ? props.fallback : null)}
      />
      {props.label}
      <input
        type="number"
        className="cc-ratio"
        aria-label={props.label}
        min={props.min}
        max={props.max}
        step={props.step}
        disabled={props.value === null}
        value={props.value ?? props.fallback}
        onChange={(event) => {
          const value = Number(event.target.value);
          if (Number.isFinite(value) && value >= props.min && value <= props.max) props.onChange(value);
        }}
      />
    </label>
  );
}

/** Proliferation (dye dilution) analysis of a population, over the workbench. */
export function Proliferation() {
  const store = useStore();
  const platform = proliferationStore(store);
  const state = usePlatformState(platform);
  const { workspace } = useAppState();

  useEffect(() => {
    platform.reset();
  }, [platform, workspace.path]);

  useEscape(state.open, platform.hide);

  if (!state.open) return null;
  const { result, settings } = state;
  const g0 = result?.generations[0]?.mean ?? 10000;

  return (
    <div className="fj-veil">
      <div className="fj-sheet cc-sheet pf-sheet" role="dialog" aria-modal="true" aria-label="Proliferation">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">Proliferation</span>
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
            Dye parameter
            <select
              value={settings.parameter ?? ""}
              onChange={(event) => void platform.change({ parameter: Number(event.target.value), generation0: null })}
            >
              {state.parameters.map((row) => (
                <option key={row.index} value={row.index}>
                  {row.label ? `${row.name} : ${row.label}` : row.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Generations
            <select
              aria-label="Generations"
              value={settings.peaks ?? ""}
              onChange={(event) =>
                void platform.change({ peaks: event.target.value === "" ? null : Number(event.target.value) })
              }
            >
              <option value="">Auto</option>
              {Array.from({ length: 15 }, (_, i) => i + 2).map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </select>
          </label>
          <Fixed
            label="Ratio"
            value={settings.ratio}
            fallback={0.5}
            min={0.2}
            max={0.8}
            step={0.01}
            onChange={(ratio) => void platform.change({ ratio })}
          />
          <Fixed
            label="CV %"
            value={settings.cv}
            fallback={result ? Math.round(result.cv * 10) / 10 : 25}
            min={0.5}
            max={200}
            step={0.5}
            onChange={(cv) => void platform.change({ cv })}
          />
          <Fixed
            label="Generation 0 at"
            value={settings.generation0}
            fallback={Math.round(g0)}
            min={1}
            max={1e9}
            step={1}
            onChange={(generation0) => void platform.change({ generation0 })}
          />
        </div>

        <div className="cc-body" aria-busy={state.loading}>
          {state.problem ? (
            <p className="cc-empty">{state.problem}</p>
          ) : result ? (
            <>
              <ProliferationChart result={result} />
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
            Not yet compared with FlowJo's own proliferation numbers. Generation 0 is the brightest peak unless it is fixed.
          </span>
        </footer>
      </div>
    </div>
  );
}
