// The qFACS screen's charts: the bead curve, the binding curves and the plate map.
// Plain SVG on the plot tokens of tokens.css, so they follow the theme.

import type {
  BeadCurve,
  FitRow,
  LayoutLine,
  SampleUse,
  WellResult,
} from "../../state/qfacs";
import { mathStore } from "../../state/math";
import { useStore } from "../../state/store";
import { short, whole } from "./format";

/** Beads: four circles of rising size. */
export const BeadsIcon = () => (
  <svg
    className="icon"
    width={16}
    height={16}
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.5"
    aria-hidden="true"
  >
    <circle cx="2.6" cy="11.5" r="1.1" />
    <circle cx="5.8" cy="10.2" r="1.6" />
    <circle cx="9.4" cy="8.4" r="2.1" />
    <circle cx="13.2" cy="6" r="2.4" />
  </svg>
);

export const W = 300;
export const H = 200;
export const PAD = { left: 52, right: 12, top: 12, bottom: 34 };

interface Axis {
  min: number;
  max: number;
  log: boolean;
}

export function scale(axis: Axis, from: number, to: number): (v: number) => number {
  const f = (v: number) => (axis.log ? Math.log10(v) : v);
  const lo = f(axis.min);
  const hi = f(axis.max);
  return (v: number) => from + ((f(v) - lo) / (hi - lo || 1)) * (to - from);
}

export function decades(min: number, max: number): number[] {
  const out: number[] = [];
  for (
    let e = Math.floor(Math.log10(min));
    e <= Math.ceil(Math.log10(max));
    e++
  )
    out.push(10 ** e);
  return out.filter((v) => v >= min * 0.999 && v <= max * 1.001);
}

function linearTicks(max: number): number[] {
  if (max <= 0) return [0];
  const step0 = max / 4;
  const mag = 10 ** Math.floor(Math.log10(step0));
  const step =
    [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= step0) ?? step0;
  // Ticks up to the first one at or past the top, so the data stays inside.
  const out: number[] = [0];
  while ((out[out.length - 1] as number) < max) out.push(out.length * step);
  return out;
}

function tickLabel(v: number): string {
  if (v === 0) return "0";
  const e = Math.log10(Math.abs(v));
  if (Number.isInteger(e) && (e >= 5 || e <= -3)) return `1e${e}`;
  return v.toLocaleString("en-US", { maximumFractionDigits: 3 });
}

export function Frame({
  x,
  y,
  xTicks,
  yTicks,
  xLabel,
  yLabel,
  children,
  title,
}: {
  x: (v: number) => number;
  y: (v: number) => number;
  xTicks: number[];
  yTicks: number[];
  xLabel: string;
  yLabel: string;
  children: React.ReactNode;
  title: string;
}) {
  return (
    <svg
      className="qfacs-chart"
      viewBox={`0 0 ${W} ${H}`}
      role="img"
      aria-label={title}
    >
      <rect
        x={PAD.left}
        y={PAD.top}
        width={W - PAD.left - PAD.right}
        height={H - PAD.top - PAD.bottom}
        className="qfacs-chart-surface"
      />
      {xTicks.map((t) => (
        <g key={`x${t}`}>
          <line
            x1={x(t)}
            x2={x(t)}
            y1={PAD.top}
            y2={H - PAD.bottom}
            className="qfacs-chart-grid"
          />
          <text
            x={x(t)}
            y={H - PAD.bottom + 13}
            textAnchor="middle"
            className="qfacs-chart-tick"
          >
            {tickLabel(t)}
          </text>
        </g>
      ))}
      {yTicks.map((t) => (
        <g key={`y${t}`}>
          <line
            x1={PAD.left}
            x2={W - PAD.right}
            y1={y(t)}
            y2={y(t)}
            className="qfacs-chart-grid"
          />
          <text
            x={PAD.left - 5}
            y={y(t) + 3.5}
            textAnchor="end"
            className="qfacs-chart-tick"
          >
            {tickLabel(t)}
          </text>
        </g>
      ))}
      <text
        x={(PAD.left + W - PAD.right) / 2}
        y={H - 4}
        textAnchor="middle"
        className="qfacs-chart-label"
      >
        {xLabel}
      </text>
      <text
        transform={`translate(11 ${(PAD.top + H - PAD.bottom) / 2}) rotate(-90)`}
        textAnchor="middle"
        className="qfacs-chart-label"
      >
        {yLabel}
      </text>
      {children}
    </svg>
  );
}

/** The bead curve: log gMFI against log PE per bead, with the fitted line. */
export function BeadChart({ curve }: { curve: BeadCurve }) {
  const xs = curve.pe;
  const ys = curve.gmfi;
  const xAxis = {
    min: 10 ** Math.floor(Math.log10(Math.min(...xs))),
    max: 10 ** Math.ceil(Math.log10(Math.max(...xs))),
    log: true,
  };
  const line = (pe: number) =>
    10 ** (curve.slope * Math.log10(pe) + curve.intercept);
  const yLo = Math.min(...ys, line(xAxis.min));
  const yHi = Math.max(...ys, line(xAxis.max));
  const yAxis = {
    min: 10 ** Math.floor(Math.log10(yLo)),
    max: 10 ** Math.ceil(Math.log10(yHi)),
    log: true,
  };
  const x = scale(xAxis, PAD.left, W - PAD.right);
  const y = scale(yAxis, H - PAD.bottom, PAD.top);
  return (
    <Frame
      x={x}
      y={y}
      xTicks={decades(xAxis.min, xAxis.max)}
      yTicks={decades(yAxis.min, yAxis.max)}
      xLabel="PE molecules per bead"
      yLabel="gMFI"
      title={`Bead curve ${curve.bead_run}`}
    >
      <line
        x1={x(xAxis.min)}
        y1={y(line(xAxis.min))}
        x2={x(xAxis.max)}
        y2={y(line(xAxis.max))}
        className="qfacs-fit"
      />
      {xs.map((pe, k) => (
        <circle
          key={k}
          cx={x(pe)}
          cy={y(ys[k] ?? 1)}
          r={4}
          className="qfacs-point"
        >
          <title>
            {`PE/bead ${whole(pe)}, gMFI ${short(ys[k], 4)}, recovery ${Math.round((curve.recovery[k] ?? 0) * 100)}%`}
          </title>
        </circle>
      ))}
    </Frame>
  );
}

function predict(fit: FitRow["fit"], c: number): number | null {
  if (fit.bmax === null || fit.kd === null) return null;
  return (fit.bmax * c) / (fit.kd + c) + (fit.ns ?? 0) * c;
}

/** A binding curve: the points and the fit on a log concentration axis. */
export function BindingChart({ row }: { row: FitRow }) {
  const ns = row.model === "NS";
  const xs = row.points.map((p) => p[0]).filter((v) => v > 0);
  if (xs.length === 0)
    return <div className="qfacs-chart-empty">No points</div>;
  const lo = Math.min(...xs);
  const hi = Math.max(...xs);
  const xAxis = {
    min: 10 ** Math.floor(Math.log10(lo)),
    max: 10 ** Math.ceil(Math.log10(hi * 1.5)),
    log: true,
  };
  const curve: [number, number, number | null][] = [];
  if (row.antigens !== null && !row.fit.nd) {
    const a = Math.log10(lo / 1.5);
    const b = Math.log10(hi * 1.5);
    for (let k = 0; k < 40; k++) {
      const c = 10 ** (a + ((b - a) * k) / 39);
      const v = predict(row.fit, c);
      if (v !== null) {
        const saturable =
          ns && row.fit.bmax !== null && row.fit.kd !== null
            ? (row.fit.bmax * c) / (row.fit.kd + c)
            : null;
        curve.push([c, v, saturable]);
      }
    }
  }
  const top = Math.max(
    0,
    ...row.points.map((p) => p[1]),
    ...curve.map((p) => p[1]),
  );
  const yTicks = linearTicks(top * 1.05);
  const yAxis = { min: 0, max: yTicks[yTicks.length - 1] || 1, log: false };
  const x = scale(xAxis, PAD.left, W - PAD.right);
  const y = scale(yAxis, H - PAD.bottom, PAD.top);
  const path = (k: 1 | 2) =>
    curve
      .filter((p) => p[k] !== null)
      .map(
        (p, i) =>
          `${i === 0 ? "M" : "L"}${x(p[0]).toFixed(1)},${y(p[k] as number).toFixed(1)}`,
      )
      .join("");
  return (
    <Frame
      x={x}
      y={y}
      xTicks={decades(xAxis.min, xAxis.max)}
      yTicks={yTicks}
      xLabel="Concentration (µg/mL)"
      yLabel={ns ? "ABC (total)" : "Specific ABC"}
      title={`${row.cell_line} ${row.reagent} ${ns ? "NS fit" : "isotype subtracted"}`}
    >
      {curve.length > 0 && <path d={path(1)} className="qfacs-fit" />}
      {ns && curve.length > 0 && (
        <path d={path(2)} className="qfacs-fit saturable" />
      )}
      {row.points.map(([c, v], k) =>
        c > 0 ? (
          <circle
            key={k}
            cx={x(c)}
            cy={y(Math.max(0, v))}
            r={3.5}
            className={v < 0 ? "qfacs-point below" : "qfacs-point"}
          >
            <title>{`${short(c, 3)} µg/mL: ${whole(v)}`}</title>
          </circle>
        ) : null,
      )}
    </Frame>
  );
}

const ROW_LETTERS = "ABCDEFGH";

/**
 * The plate layout: one cell per well, coloured by what the layout puts there; after a run each
 * cell also says whether its sample was found and measured.
 */
export function PlateMap({
  plate,
  layout,
  reagentColor,
  wells,
  uses,
}: {
  plate: string;
  layout: LayoutLine[];
  reagentColor: (name: string) => string;
  wells: WellResult[] | null;
  uses: SampleUse[] | null;
}) {
  const lines = layout.filter((line) => line.plate_id === plate);
  const cell = (row: string, col: number) => {
    for (const line of lines) {
      if (line.row !== row) continue;
      if (line.blank_cols.includes(col))
        return { line, blank: true, point: null as number | null };
      if (col >= line.first_col && col < line.first_col + line.n_points) {
        return { line, blank: false, point: col - line.first_col + 1 };
      }
    }
    return null;
  };
  return (
    <div
      className="qfacs-plate"
      role="grid"
      aria-label={`Plate ${plate} layout`}
    >
      <div className="qfacs-plate-corner" />
      {Array.from({ length: 12 }, (_, c) => (
        <div key={`h${c}`} className="qfacs-plate-head">
          {c + 1}
        </div>
      ))}
      {[...ROW_LETTERS].map((row) => (
        <PlateRow
          key={row}
          row={row}
          cell={cell}
          plate={plate}
          reagentColor={reagentColor}
          wells={wells}
          uses={uses}
        />
      ))}
    </div>
  );
}

function PlateRow({
  row,
  cell,
  plate,
  reagentColor,
  wells,
  uses,
}: {
  row: string;
  cell: (
    row: string,
    col: number,
  ) => { line: LayoutLine; blank: boolean; point: number | null } | null;
  plate: string;
  reagentColor: (name: string) => string;
  wells: WellResult[] | null;
  uses: SampleUse[] | null;
}) {
  const store = useStore();
  return (
    <>
      <div className="qfacs-plate-head">{row}</div>
      {Array.from({ length: 12 }, (_, c) => {
        const col = c + 1;
        const name = `${row}${String(col).padStart(2, "0")}`;
        const what = cell(row, col);
        const result =
          wells?.find(
            (w) => w.well.plate_id === plate && w.well.well === name,
          ) ?? null;
        const use =
          uses?.find((u) => u.plate === plate && u.well === name) ?? null;
        const missing =
          wells !== null &&
          what !== null &&
          (result === null || result.gmfi === null);
        const lines = [name];
        if (what) {
          lines.push(
            `${what.line.cell_line} · ${what.blank ? "no antibody" : what.line.reagent}`,
          );
          if (what.point !== null) {
            const conc =
              what.line.top_conc_ug_ml /
              what.line.dilution_factor ** (what.point - 1);
            lines.push(`${short(conc, 3)} µg/mL (point ${what.point})`);
          }
        }
        if (use) lines.push(`${use.name}: ${use.used}`);
        if (result) {
          lines.push(
            `Live ${whole(result.count)}, PE gMFI ${short(result.gmfi, 4)}`,
          );
          if (result.flags.length > 0) lines.push(result.flags.join("; "));
        }
        const opacity =
          what && what.point !== null
            ? 1 - ((what.point - 1) / Math.max(what.line.n_points, 1)) * 0.7
            : 1;
        return (
          <div
            key={name}
            role="gridcell"
            aria-label={lines.join(", ")}
            title={lines.join("\n")}
            className={[
              "qfacs-well",
              what === null ? "empty" : what.blank ? "blank" : "titration",
              missing ? "missing" : "",
              result && result.flags.length > 0 ? "flagged" : "",
            ].join(" ")}
          >
            {what && !what.blank && (
              <span
                className="qfacs-well-fill"
                style={{ background: reagentColor(what.line.reagent), opacity }}
              />
            )}
            {result !== null && result.pe !== null && (
              <button
                type="button"
                className="qfacs-well-math"
                aria-haspopup="dialog"
                aria-label={`See the math of ${name}`}
                title={`${lines.join("\n")}\nClick to see its math`}
                onClick={() =>
                  mathStore(store).show({
                    command: "math.qfacs",
                    args: { of: "well", plate, well: name },
                  })
                }
              />
            )}
          </div>
        );
      })}
    </>
  );
}
