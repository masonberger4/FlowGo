// The LEGENDplex gating review: each well's bead gates on scatter and on the classification
// channel, to look at, mark reviewed, edit by dragging, and stamp to every well.

import { useEffect, useRef, useState } from "react";
import {
  type BeadGates,
  type BeadSet,
  GATE_SD,
  type LegendplexState,
  type LegendplexStore,
  scatterSet,
  type WellEvents,
} from "../../state/legendplex";

const SIZE = 260;
const PADDING = 28;
const BINS = 90;

type Axis = { min: number; max: number };

const range = (values: number[]): Axis => {
  let min = Infinity;
  let max = -Infinity;
  for (const v of values) {
    if (v < min) min = v;
    if (v > max) max = v;
  }
  if (!(max > min)) return { min: 0, max: 6 };
  const pad = (max - min) * 0.04;
  return { min: min - pad, max: max + pad };
};

const to = (axis: Axis, from: number, end: number) => (v: number) =>
  from + ((v - axis.min) / (axis.max - axis.min)) * (end - from);
const back = (axis: Axis, from: number, end: number) => (p: number) =>
  axis.min + ((p - from) / (end - from)) * (axis.max - axis.min);

const clone = (g: BeadGates): BeadGates => JSON.parse(JSON.stringify(g)) as BeadGates;

/** The SVG point under a pointer event, in the SVG's own units. */
function svgPoint(svg: SVGSVGElement, event: React.PointerEvent): [number, number] {
  const box = svg.getBoundingClientRect();
  const vb = svg.viewBox.baseVal;
  return [((event.clientX - box.left) / box.width) * vb.width, ((event.clientY - box.top) / box.height) * vb.height];
}

/** Log FSC against log SSC with the two bead sets' gates; drag a gate to move it. */
function ScatterPlot({
  data,
  gates,
  onChange,
}: {
  data: WellEvents;
  gates: BeadGates;
  onChange: (g: BeadGates) => void;
}) {
  const svg = useRef<SVGSVGElement>(null);
  const [drag, setDrag] = useState<{ k: number; from: [number, number]; center: [number, number] } | null>(null);
  const xa = range(data.fsc);
  const ya = range(data.ssc);
  const x = to(xa, PADDING, SIZE - 6);
  const y = to(ya, SIZE - PADDING, 6);
  const xb = back(xa, PADDING, SIZE - 6);
  const yb = back(ya, SIZE - PADDING, 6);
  return (
    <svg
      ref={svg}
      viewBox={`0 0 ${SIZE} ${SIZE}`}
      className="legendplex-gate-plot"
      role="img"
      aria-label="Bead scatter gates"
      onPointerMove={(e) => {
        if (drag === null || svg.current === null) return;
        const [px, py] = svgPoint(svg.current, e);
        const next = clone(gates);
        const g = next.scatter[drag.k];
        if (!g) return;
        g[1] = [drag.center[0] + xb(px) - xb(drag.from[0]), drag.center[1] + yb(py) - yb(drag.from[1])];
        onChange(next);
      }}
      onPointerUp={() => setDrag(null)}
      onPointerLeave={() => setDrag(null)}
    >
      <rect x={PADDING} y={6} width={SIZE - PADDING - 6} height={SIZE - PADDING - 6} className="legendplex-gate-bg" />
      {data.fsc.map((f, i) => (
        <rect key={i} x={x(f)} y={y(data.ssc[i] as number)} width={1.2} height={1.2} className="legendplex-dot" />
      ))}
      {gates.scatter.map(([set, c, sd], k) => (
        <g key={set}>
          <ellipse
            cx={x(c[0])}
            cy={y(c[1])}
            rx={Math.abs(x(c[0] + GATE_SD * sd[0]) - x(c[0]))}
            ry={Math.abs(y(c[1] + GATE_SD * sd[1]) - y(c[1]))}
            className="legendplex-gate"
            role="button"
            aria-label={`Beads ${set} gate`}
            onPointerDown={(e) => {
              if (svg.current === null) return;
              (e.target as Element).setPointerCapture?.(e.pointerId);
              setDrag({ k, from: svgPoint(svg.current, e), center: [c[0], c[1]] });
            }}
          />
          <text x={x(c[0])} y={y(c[1]) - Math.abs(y(c[1] + GATE_SD * sd[1]) - y(c[1])) - 4} className="legendplex-gate-label">
            {`Beads ${set}`}
          </text>
        </g>
      ))}
      <text x={SIZE / 2} y={SIZE - 6} className="legendplex-axis">
        FSC (log)
      </text>
      <text x={10} y={SIZE / 2} className="legendplex-axis" transform={`rotate(-90 10 ${SIZE / 2})`}>
        SSC (log)
      </text>
    </svg>
  );
}

/** A bead set's classification histogram with its bead ID intervals; drag an edge to move it. */
function IdHistogram({
  set,
  data,
  gates,
  onChange,
}: {
  set: BeadSet;
  data: WellEvents;
  gates: BeadGates;
  onChange: (g: BeadGates) => void;
}) {
  const svg = useRef<SVGSVGElement>(null);
  const [drag, setDrag] = useState<{ k: number; edge: 2 | 3 } | null>(null);
  const values: number[] = [];
  for (let i = 0; i < data.fsc.length; i++) {
    if (scatterSet(gates, data.fsc[i] as number, data.ssc[i] as number) === set)
      values.push(data.classification[i] as number);
  }
  const xa = range(data.classification);
  const width = SIZE * 1.6;
  const x = to(xa, PADDING, width - 6);
  const xb = back(xa, PADDING, width - 6);
  const counts = new Array<number>(BINS).fill(0);
  for (const v of values) {
    const b = Math.min(BINS - 1, Math.max(0, Math.floor(((v - xa.min) / (xa.max - xa.min)) * BINS)));
    counts[b] = (counts[b] ?? 0) + 1;
  }
  const top = Math.max(1, ...counts);
  const h = SIZE * 0.6;
  const y = (c: number) => h - PADDING - (c / top) * (h - PADDING - 6);
  const binW = (width - 6 - PADDING) / BINS;
  const ids = gates.ids.map((g, k) => [g, k] as const).filter(([g]) => g[0] === set);
  return (
    <svg
      ref={svg}
      viewBox={`0 0 ${width} ${h}`}
      className="legendplex-gate-plot wide"
      role="img"
      aria-label={`Beads ${set} ID gates`}
      onPointerMove={(e) => {
        if (drag === null || svg.current === null) return;
        const [px] = svgPoint(svg.current, e);
        const next = clone(gates);
        const g = next.ids[drag.k];
        if (!g) return;
        g[drag.edge] = xb(px);
        if (g[2] > g[3]) [g[2], g[3]] = [g[3], g[2]];
        onChange(next);
      }}
      onPointerUp={() => setDrag(null)}
      onPointerLeave={() => setDrag(null)}
    >
      <rect x={PADDING} y={6} width={width - PADDING - 6} height={h - PADDING - 6} className="legendplex-gate-bg" />
      {counts.map((c, b) =>
        c > 0 ? (
          <rect key={b} x={PADDING + b * binW} y={y(c)} width={binW} height={h - PADDING - y(c)} className="legendplex-bar" />
        ) : null,
      )}
      {ids.map(([[, id, lo, hi], k]) =>
        Number.isFinite(lo) && Number.isFinite(hi) ? (
          <g key={id}>
            <rect x={x(lo)} y={6} width={Math.max(1, x(hi) - x(lo))} height={h - PADDING - 6} className="legendplex-band" />
            <text x={(x(lo) + x(hi)) / 2} y={16} className="legendplex-gate-label">{`${set}${id}`}</text>
            {([2, 3] as const).map((edge) => (
              <line
                key={edge}
                x1={x(edge === 2 ? lo : hi)}
                x2={x(edge === 2 ? lo : hi)}
                y1={6}
                y2={h - PADDING}
                className="legendplex-edge"
                role="button"
                aria-label={`${set}${id} ${edge === 2 ? "low" : "high"} edge`}
                onPointerDown={(e) => {
                  (e.target as Element).setPointerCapture?.(e.pointerId);
                  setDrag({ k, edge });
                }}
              />
            ))}
          </g>
        ) : null,
      )}
      <text x={width / 2} y={h - 6} className="legendplex-axis">
        Classification (log)
      </text>
    </svg>
  );
}

export function GatingReview({ lp, state }: { lp: LegendplexStore; state: LegendplexState }) {
  const run = state.run;
  const config = state.view?.config;
  const wells = (run?.samples ?? []).filter((s) => s.used === "used" && s.well !== null);
  const [picked, setPicked] = useState<string | null>(null);
  const [data, setData] = useState<WellEvents | null>(null);
  const [draft, setDraft] = useState<BeadGates | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const current = wells.find((w) => w.well === picked) ?? null;
  const edited = config?.edited_gates ?? {};
  const reviewed = config?.reviewed ?? [];
  const key = current ? `${current.sample}:${current.well}:${JSON.stringify(edited[current.well as string] ?? null)}` : "";

  useEffect(() => {
    if (current === null) return;
    let live = true;
    setProblem(null);
    lp.events(current.sample, current.well as string).then(
      (d) => {
        if (!live) return;
        setData(d);
        setDraft(clone(d.gates));
      },
      (e: unknown) => live && setProblem(String((e as { message?: string }).message ?? e)),
    );
    return () => {
      live = false;
    };
    // The key holds the sample, the well and its stored gates.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lp, key]);

  if (run === null || config === undefined || config.source !== "auto") return null;
  const change = (patch: Partial<typeof config>, label: string) => void lp.change({ ...config, ...patch }, label);
  const beadsFound = (well: string) =>
    Object.values(run.measurements[well] ?? {}).reduce((t, s) => t + s.count, 0);
  const dirty = draft !== null && data !== null && JSON.stringify(draft) !== JSON.stringify(data.gates);

  return (
    <section className="legendplex-review" aria-label="Gating review">
      <h2>Gating review</h2>
      <p className="qfacs-hint">
        Pick a well to see its bead gates. Drag a scatter gate or an ID edge, then save; stamp a well's gates to every
        well to use them everywhere. Saved gates take the place of the automatic ones.
      </p>
      <div className="legendplex-review-body">
        <table className="qfacs-table compact" aria-label="Gated wells">
          <thead>
            <tr>
              <th>Well</th>
              <th>File</th>
              <th>Beads</th>
              <th>Gates</th>
              <th>Reviewed</th>
            </tr>
          </thead>
          <tbody>
            {wells.map((w) => {
              const well = w.well as string;
              return (
                <tr
                  key={well}
                  className={well === picked ? "picked" : ""}
                  onClick={() => setPicked(well)}
                  aria-selected={well === picked}
                >
                  <td>
                    <button type="button" className="button quiet" onClick={() => setPicked(well)}>
                      {well}
                    </button>
                  </td>
                  <td>{w.name}</td>
                  <td>{beadsFound(well)}</td>
                  <td>{well in edited ? "edited" : "auto"}</td>
                  <td>
                    <input
                      type="checkbox"
                      aria-label={`${well} reviewed`}
                      checked={reviewed.includes(well)}
                      onClick={(e) => e.stopPropagation()}
                      onChange={(e) =>
                        change(
                          {
                            reviewed: e.target.checked
                              ? [...reviewed, well]
                              : reviewed.filter((r) => r !== well),
                          },
                          e.target.checked ? `Mark LEGENDplex well ${well} reviewed` : `Unmark LEGENDplex well ${well}`,
                        )
                      }
                    />
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {current !== null && (
          <div className="legendplex-review-well">
            <h3>
              {current.well} · {current.name}
              {data ? ` · ${data.events} events${data.fsc.length < data.events ? `, ${data.fsc.length} shown` : ""}` : ""}
            </h3>
            {problem && <p className="qfacs-problem">{problem}</p>}
            {data && draft && (
              <>
                <div className="legendplex-review-plots">
                  <ScatterPlot data={data} gates={draft} onChange={setDraft} />
                  <div>
                    <IdHistogram set="A" data={data} gates={draft} onChange={setDraft} />
                    <IdHistogram set="B" data={data} gates={draft} onChange={setDraft} />
                  </div>
                </div>
                <div className="legendplex-review-actions">
                  <button
                    type="button"
                    className="button primary"
                    disabled={!dirty}
                    onClick={() =>
                      change(
                        { edited_gates: { ...edited, [current.well as string]: draft } },
                        `Edit the LEGENDplex gates of ${current.well}`,
                      )
                    }
                  >
                    Save gates
                  </button>
                  <button type="button" className="button" disabled={!dirty} onClick={() => setDraft(clone(data.gates))}>
                    Undo changes
                  </button>
                  <button
                    type="button"
                    className="button"
                    disabled={!(current.well as string in edited)}
                    onClick={() => {
                      const { [current.well as string]: _, ...rest } = edited;
                      change({ edited_gates: rest }, `Use automatic LEGENDplex gates in ${current.well}`);
                    }}
                  >
                    Automatic gates
                  </button>
                  <button
                    type="button"
                    className="button"
                    onClick={() =>
                      change(
                        {
                          edited_gates: Object.fromEntries(wells.map((w) => [w.well as string, clone(draft)])),
                        },
                        `Stamp the LEGENDplex gates of ${current.well} to every well`,
                      )
                    }
                  >
                    Stamp to every well
                  </button>
                </div>
              </>
            )}
          </div>
        )}
      </div>
    </section>
  );
}
