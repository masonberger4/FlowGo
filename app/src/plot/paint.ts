// Draws a plot on a 2D canvas. Nothing here needs a graphics card: the
// engine has already counted the events into a grid, and painting the grid
// is a few hundred thousand cells of work on any machine. The plot types
// (dot, density, contour) are different pictures of the same grid, so
// changing the type asks the engine for nothing; a histogram is the engine's
// row of bins for one parameter.

import type { GridFrame, HistogramFrame, PlotFrame } from "../engine/frame";
import type { Axis, Tick } from "../engine/types";
import { valueAt } from "./axes";
import { blurGrid, blurRow, contourSegments, countTicks, halveGrid, probabilityLevels } from "./smooth";

/** How a frame is drawn. A histogram frame is always drawn as a histogram. */
export type PlotKind = "density" | "dot" | "contour" | "histogram";

/** What a histogram's height means: events per bin, or percent of the tallest bin. */
export type HistogramY = "count" | "peak";

export interface PaintOptions {
  kind: PlotKind;
  histogramY: HistogramY;
  /** The step of probability between contours, 0.1 for every 10%. */
  contourStep?: number;
  /** False leaves the axis titles out, for a surface that shows them as buttons. */
  titles?: boolean;
  /** Another sample's counts on the same axes, painted in grey under the plot's own. */
  behind?: PlotFrame | null;
  /** A small plot among many: thin margins, and ticks without numbers or titles. */
  compact?: boolean;
}

export interface PlotTheme {
  surface: string;
  /** Axis lines, ticks and tick labels. */
  ink: string;
  /** Axis titles. */
  inkStrong: string;
  /** Lines across the plot at labelled ticks. */
  grid: string;
  /** What lies behind the plot for comparison. */
  behind: string;
  /** 256 colours, four bytes each. */
  ramp: Uint8ClampedArray;
  font: string;
}

/** The rectangle of the canvas that holds the data, in CSS pixels. */
export interface PlotRect {
  left: number;
  top: number;
  width: number;
  height: number;
}

const MARGIN = { left: 62, right: 16, top: 14, bottom: 46 };
const COMPACT_MARGIN = { left: 9, right: 4, top: 4, bottom: 9 };

export function plotRect(width: number, height: number, compact = false): PlotRect {
  const margin = compact ? COMPACT_MARGIN : MARGIN;
  return {
    left: margin.left,
    top: margin.top,
    width: Math.max(1, width - margin.left - margin.right),
    height: Math.max(1, height - margin.top - margin.bottom),
  };
}

export function axisTitle(axis: Axis): string {
  return axis.label && axis.label !== axis.name ? `${axis.name} · ${axis.label}` : axis.name;
}

/** How far along the ramp the thinnest occupied bin starts, so it stays visible. */
const FLOOR = 0.12;
/** Where on the ramp the one colour of a dot plot is taken from. */
const DOT = 200;
/** And the colour of a contour plot's outliers, which stay behind its lines. */
const OUTLIER = 22;

// ---- what is worked out from a frame, once ----

interface Smoothed {
  values: Float32Array;
  peak: number;
}

/** A grid's counts at half its size along each axis (where it is large enough to halve), blurred. */
interface Coarse extends Smoothed {
  columns: number;
  rows: number;
}

interface Contours {
  columns: number;
  rows: number;
  /** The smoothed density the lines were traced on. */
  density: Float32Array;
  /** Rising densities; the first one's line holds all but one step of the events. */
  levels: number[];
  lines: number[][];
}

const smoothedGrids = new WeakMap<GridFrame, Coarse>();
const contourSets = new WeakMap<GridFrame, Map<number, Contours>>();
const smoothedRows = new WeakMap<HistogramFrame, Smoothed>();

function peakOf(values: Float32Array): number {
  let peak = 0;
  for (let i = 0; i < values.length; i++) if ((values[i] as number) > peak) peak = values[i] as number;
  return peak;
}

/**
 * The grid's counts gathered two by two along each axis and blurred by
 * `sigma` of those larger cells. Smoothing at half the size is a fraction
 * of the work and is where a plot's redraw time goes.
 */
function coarseGrid(frame: GridFrame, sigma: (columns: number) => number): Coarse {
  const [fullColumns, fullRows] = frame.header.bins;
  const halve = fullColumns >= 256 && fullRows >= 256;
  const columns = halve ? fullColumns >> 1 : fullColumns;
  const rows = halve ? fullRows >> 1 : fullRows;
  const counts = halve ? halveGrid(frame.counts, fullColumns, fullRows) : frame.counts;
  const values = blurGrid(counts, columns, rows, sigma(columns));
  return { columns, rows, values, peak: peakOf(values) };
}

/** How crowded each part of the grid is, for the density plot's colours. */
function smoothedGrid(frame: GridFrame): Coarse {
  let found = smoothedGrids.get(frame);
  if (found === undefined) {
    found = coarseGrid(frame, (columns) => Math.max(0.8, columns / 200));
    smoothedGrids.set(frame, found);
  }
  return found;
}

/** Contours at equal steps of probability, traced on a coarser, smoother grid. */
function contoursOf(frame: GridFrame, step: number): Contours {
  let sets = contourSets.get(frame);
  if (sets === undefined) {
    sets = new Map();
    contourSets.set(frame, sets);
  }
  let found = sets.get(step);
  if (found === undefined) {
    // Fewer events need a wider blur before their contours mean anything.
    const shown = frame.header.shown;
    const { columns, rows, values } = coarseGrid(
      frame,
      (across) => (across / 256) * (shown >= 200_000 ? 2 : shown >= 20_000 ? 3 : 4.5),
    );
    const levels = probabilityLevels(values, step);
    found = { columns, rows, density: values, levels, lines: contourSegments(values, columns, rows, levels) };
    sets.set(step, found);
  }
  return found;
}

/** The histogram's bins blurred a little, as FlowJo draws them. */
function smoothedRow(frame: HistogramFrame): Smoothed {
  let found = smoothedRows.get(frame);
  if (found === undefined) {
    // Fewer events make a rougher row, which takes a wider blur to read.
    const shown = frame.header.shown;
    const width = shown >= 200_000 ? 1 : shown >= 20_000 ? 1.6 : 2.4;
    const values = blurRow(frame.counts, Math.max(0.6, (frame.counts.length / 200) * width));
    found = { values, peak: peakOf(values) };
    smoothedRows.set(frame, found);
  }
  return found;
}

// ---- the pictures ----

/**
 * For each cell along one axis of the full grid, the coarse cell below it
 * and how far towards the next one it lies, so that the coarse grid can be
 * read smoothly between its cells.
 */
function between(full: number, coarse: number): { low: Int32Array; part: Float32Array } {
  const low = new Int32Array(full);
  const part = new Float32Array(full);
  for (let i = 0; i < full; i++) {
    const at = Math.min(coarse - 1, Math.max(0, ((i + 0.5) * coarse) / full - 0.5));
    const cell = Math.min(coarse - 2, Math.floor(at));
    low[i] = Math.max(0, cell);
    part[i] = coarse < 2 ? 0 : at - cell;
  }
  return { low, part };
}

/** Every occupied bin in the colour its neighbourhood's density gives it. */
function densityImage(frame: GridFrame, ramp: Uint8ClampedArray): ImageData {
  const [columns, rows] = frame.header.bins;
  const image = new ImageData(columns, rows);
  const pixels = new Uint32Array(image.data.buffer);
  const colours = new Uint32Array(ramp.buffer, ramp.byteOffset, 256);
  const { counts } = frame;
  const smooth = smoothedGrid(frame);
  const across = between(columns, smooth.columns);
  const up = between(rows, smooth.rows);
  const next = smooth.columns < 2 ? 0 : 1;
  const above = smooth.rows < 2 ? 0 : smooth.columns;
  const { values } = smooth;
  // Densities are compressed by a logarithm, because a few bins hold most
  // of the events.
  const scale = smooth.peak > 0 ? (255 * (1 - FLOOR)) / Math.log1p(smooth.peak) : 0;
  const base = 255 * FLOOR + 0.5;
  for (let row = 0; row < rows; row++) {
    const source = row * columns;
    const target = (rows - 1 - row) * columns; // the image's first row is the highest y
    const under = (up.low[row] as number) * smooth.columns;
    const rise = up.part[row] as number;
    for (let column = 0; column < columns; column++) {
      if (counts[source + column] === 0) continue; // stays transparent: the surface shows
      const at = under + (across.low[column] as number);
      const run = across.part[column] as number;
      const lower = (values[at] as number) * (1 - run) + (values[at + next] as number) * run;
      const upper = (values[at + above] as number) * (1 - run) + (values[at + above + next] as number) * run;
      const density = lower * (1 - rise) + upper * rise;
      pixels[target + column] = colours[Math.min(255, (base + Math.log1p(density) * scale) | 0)] as number;
    }
  }
  return image;
}

/** A ramp whose first colour is opaque. */
const SOLID = new Uint8ClampedArray(1024).fill(255);

/** Every occupied bin in one colour. `keep` leaves out the bins it answers false for. */
function dotImage(
  frame: GridFrame,
  ramp: Uint8ClampedArray,
  shade = DOT,
  keep?: (column: number, row: number) => boolean,
): ImageData {
  const [columns, rows] = frame.header.bins;
  const image = new ImageData(columns, rows);
  const pixels = new Uint32Array(image.data.buffer);
  const colour = new Uint32Array(ramp.buffer, ramp.byteOffset, 256)[shade] as number;
  const { counts } = frame;
  for (let row = 0; row < rows; row++) {
    const source = row * columns;
    const target = (rows - 1 - row) * columns;
    for (let column = 0; column < columns; column++) {
      if (counts[source + column] === 0) continue;
      if (keep !== undefined && !keep(column, row)) continue;
      pixels[target + column] = colour;
    }
  }
  return image;
}

/** Paints every occupied bin of a grid in one CSS colour. */
function paintBehind(context: CanvasRenderingContext2D, rect: PlotRect, frame: GridFrame, colour: string): void {
  const [columns, rows] = frame.header.bins;
  const stencil = document.createElement("canvas");
  stencil.width = columns;
  stencil.height = rows;
  const inner = stencil.getContext("2d");
  if (inner === null) return;
  // Any opaque colour does for the shape: the fill then takes its place.
  inner.putImageData(dotImage(frame, SOLID, 0), 0, 0);
  inner.globalCompositeOperation = "source-in";
  inner.fillStyle = colour;
  inner.fillRect(0, 0, columns, rows);
  context.imageSmoothingEnabled = false;
  context.drawImage(stencil, rect.left, rect.top, rect.width, rect.height);
}

/** A fill that deepens with each contour crossed. */
function bandImage(contours: Contours, ramp: Uint8ClampedArray): ImageData {
  const { columns, rows, density, levels } = contours;
  const image = new ImageData(columns, rows);
  const pixels = image.data;
  for (let row = 0; row < rows; row++) {
    for (let column = 0; column < columns; column++) {
      const value = density[row * columns + column] as number;
      let band = 0;
      while (band < levels.length && value >= (levels[band] as number)) band++;
      if (band === 0) continue;
      const from = Math.round(36 + (140 * band) / levels.length) * 4;
      const to = ((rows - 1 - row) * columns + column) * 4;
      pixels[to] = ramp[from] as number;
      pixels[to + 1] = ramp[from + 1] as number;
      pixels[to + 2] = ramp[from + 2] as number;
      pixels[to + 3] = 255;
    }
  }
  return image;
}

function drawImage(context: CanvasRenderingContext2D, image: ImageData, rect: PlotRect, smooth: boolean): void {
  const cells = new OffscreenCanvas(image.width, image.height);
  cells.getContext("2d")?.putImageData(image, 0, 0);
  context.imageSmoothingEnabled = smooth;
  context.drawImage(cells, rect.left, rect.top, rect.width, rect.height);
}

function rampColour(ramp: Uint8ClampedArray, index: number): string {
  const at = Math.min(255, Math.max(0, Math.round(index))) * 4;
  return `rgb(${ramp[at]} ${ramp[at + 1]} ${ramp[at + 2]})`;
}

function paintContours(
  context: CanvasRenderingContext2D,
  rect: PlotRect,
  frame: GridFrame,
  theme: PlotTheme,
  step: number,
): void {
  const contours = contoursOf(frame, step);
  const { columns, rows, density, levels, lines } = contours;
  const outermost = levels[0];
  if (outermost === undefined) {
    // Too few events for a contour: they are all outliers.
    drawImage(context, dotImage(frame, theme.ramp), rect, false);
    return;
  }
  drawImage(context, bandImage(contours, theme.ramp), rect, true);
  // Events outside the outermost contour are drawn as dots.
  const [fullColumns, fullRows] = frame.header.bins;
  const across = columns / fullColumns;
  const up = rows / fullRows;
  const outliers = dotImage(
    frame,
    theme.ramp,
    OUTLIER,
    (column, row) => (density[Math.floor(row * up) * columns + Math.floor(column * across)] as number) < outermost,
  );
  drawImage(context, outliers, rect, false);

  context.save();
  context.beginPath();
  context.rect(rect.left, rect.top, rect.width, rect.height);
  context.clip();
  context.lineWidth = 1;
  context.lineJoin = "round";
  context.lineCap = "round";
  const sx = rect.width / columns;
  const sy = rect.height / rows;
  const bottom = rect.top + rect.height;
  for (let index = 0; index < lines.length; index++) {
    const pieces = lines[index] as number[];
    context.strokeStyle = rampColour(theme.ramp, 215 + (40 * (index + 1)) / lines.length);
    context.beginPath();
    for (let i = 0; i < pieces.length; i += 4) {
      context.moveTo(rect.left + (pieces[i] as number) * sx, bottom - (pieces[i + 1] as number) * sy);
      context.lineTo(rect.left + (pieces[i + 2] as number) * sx, bottom - (pieces[i + 3] as number) * sy);
    }
    context.stroke();
  }
  context.restore();
}

/** How much taller than its tallest bin a histogram's axis is. */
const HEADROOM = 1.08;

/** A count as an axis label: 1,500 as "1,500", 25,000 as "25K". */
function countLabel(value: number): string {
  return value >= 10_000
    ? new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 }).format(value)
    : value.toLocaleString("en-US", { maximumFractionDigits: 2 });
}

/**
 * The count at the top of a histogram's axis, less the headroom. With another
 * sample behind it is the taller of the two, so that neither is cut off.
 */
function tallest(frame: HistogramFrame, behind: HistogramFrame | null): number {
  return Math.max(smoothedRow(frame).peak, behind === null ? 0 : smoothedRow(behind).peak);
}

/** The axis a histogram's heights are read against. */
export function histogramAxis(
  frame: HistogramFrame,
  mode: HistogramY,
  behind: HistogramFrame | null = null,
): { title: string; ticks: Tick[] } {
  const peak = tallest(frame, behind);
  if (mode === "peak" || peak <= 0) {
    const ticks = [0, 20, 40, 60, 80, 100].map((value) => ({ at: value / 100 / HEADROOM, label: String(value) }));
    return { title: mode === "peak" ? "% of peak" : "Count", ticks };
  }
  const top = peak * HEADROOM;
  return { title: "Count", ticks: countTicks(top).map((value) => ({ at: value / top, label: countLabel(value) })) };
}

/** The height of the histogram at a position along the x axis, as a part of the axis's height. */
export function histogramHeight(frame: HistogramFrame, fx: number): number {
  const { values, peak } = smoothedRow(frame);
  if (peak <= 0) return 0;
  const bin = Math.min(values.length - 1, Math.max(0, Math.floor(fx * values.length)));
  return (values[bin] as number) / (peak * HEADROOM);
}

/** Paints a histogram whose axis ends at `peak` and the headroom. One that lies behind is grey. */
function paintHistogram(
  context: CanvasRenderingContext2D,
  rect: PlotRect,
  frame: HistogramFrame,
  peak: number,
  theme: PlotTheme,
  behind = false,
): void {
  const { values } = smoothedRow(frame);
  if (peak <= 0) return;
  const bottom = rect.top + rect.height;
  const right = rect.left + rect.width;
  const height = (bin: number) => bottom - ((values[bin] as number) / (peak * HEADROOM)) * rect.height;
  const outline = new Path2D();
  outline.moveTo(rect.left, height(0));
  for (let bin = 0; bin < values.length; bin++) {
    outline.lineTo(rect.left + ((bin + 0.5) / values.length) * rect.width, height(bin));
  }
  outline.lineTo(right, height(values.length - 1));
  const area = new Path2D(outline);
  area.lineTo(right, bottom);
  area.lineTo(rect.left, bottom);
  area.closePath();
  context.save();
  context.globalAlpha = behind ? 0.3 : 0.42;
  context.fillStyle = behind ? theme.behind : rampColour(theme.ramp, 120);
  context.fill(area);
  context.restore();
  context.strokeStyle = behind ? theme.behind : rampColour(theme.ramp, 215);
  context.lineWidth = 1.5;
  context.lineJoin = "round";
  context.stroke(outline);
}

/** A position that puts a one-pixel line exactly on device pixels. */
function crisp(value: number): number {
  return Math.round(value) + 0.5;
}

/** The title and the ticks of each axis of a plot. */
export function plotAxes(
  frame: PlotFrame,
  histogramY: HistogramY,
  behind: PlotFrame | null = null,
): { x: { title: string; ticks: Tick[] }; y: { title: string; ticks: Tick[] } } {
  return {
    x: { title: axisTitle(frame.header.x), ticks: frame.header.x.ticks },
    y:
      frame.header.kind === "grid"
        ? { title: axisTitle(frame.header.y), ticks: frame.header.y.ticks }
        : histogramAxis(frame as HistogramFrame, histogramY, behind?.header.kind === "histogram" ? (behind as HistogramFrame) : null),
  };
}

/**
 * Paints a plot with its axes. `context` must already be scaled so that one
 * unit is one CSS pixel.
 */
export function paintPlot(
  context: CanvasRenderingContext2D,
  width: number,
  height: number,
  frame: PlotFrame,
  theme: PlotTheme,
  options: PaintOptions,
): void {
  const rect = plotRect(width, height, options.compact);
  // What lies behind must be the same kind of plot.
  const behind = options.behind?.header.kind === frame.header.kind ? options.behind : null;
  const { x, y } = plotAxes(frame, options.histogramY, behind);
  const right = rect.left + rect.width;
  const bottom = rect.top + rect.height;

  context.fillStyle = theme.surface;
  context.fillRect(0, 0, width, height);

  // Grid lines at the labelled ticks, under the data.
  context.strokeStyle = theme.grid;
  context.lineWidth = 1;
  context.beginPath();
  for (const tick of x.ticks) {
    if (tick.label === undefined) continue;
    const px = crisp(rect.left + tick.at * rect.width);
    context.moveTo(px, rect.top);
    context.lineTo(px, bottom);
  }
  for (const tick of y.ticks) {
    if (tick.label === undefined) continue;
    const py = crisp(bottom - tick.at * rect.height);
    context.moveTo(rect.left, py);
    context.lineTo(right, py);
  }
  context.stroke();

  if (behind !== null && behind.header.kind === "grid") paintBehind(context, rect, behind as GridFrame, theme.behind);

  // The data. A grid is drawn as an image stretched over the rectangle,
  // with hard edges so a bin looks like a bin.
  if (frame.header.kind === "histogram") {
    const front = frame as HistogramFrame;
    const back = behind as HistogramFrame | null;
    // As percent of peak each is measured by its own tallest bin.
    const shared = options.histogramY === "count" ? tallest(front, back) : null;
    if (back !== null) paintHistogram(context, rect, back, shared ?? smoothedRow(back).peak, theme, true);
    paintHistogram(context, rect, front, shared ?? smoothedRow(front).peak, theme);
  } else if (options.kind === "contour") {
    paintContours(context, rect, frame as GridFrame, theme, options.contourStep ?? 0.1);
  } else if (options.kind === "dot") {
    drawImage(context, dotImage(frame as GridFrame, theme.ramp), rect, false);
  } else {
    drawImage(context, densityImage(frame as GridFrame, theme.ramp), rect, false);
  }

  // The frame and the ticks.
  context.strokeStyle = theme.ink;
  context.lineWidth = 1;
  context.beginPath();
  context.rect(crisp(rect.left) - 1, crisp(rect.top) - 1, Math.round(rect.width) + 1, Math.round(rect.height) + 1);
  for (const tick of x.ticks) {
    const px = crisp(rect.left + tick.at * rect.width);
    context.moveTo(px, bottom);
    context.lineTo(px, bottom + (tick.label === undefined ? 3 : 6));
  }
  for (const tick of y.ticks) {
    const py = crisp(bottom - tick.at * rect.height);
    context.moveTo(rect.left, py);
    context.lineTo(rect.left - (tick.label === undefined ? 3 : 6), py);
  }
  context.stroke();

  if (options.compact) return;
  // Tick labels.
  context.fillStyle = theme.ink;
  context.font = `11px ${theme.font}`;
  context.textBaseline = "top";
  context.textAlign = "center";
  for (const tick of x.ticks) {
    if (tick.label !== undefined) context.fillText(tick.label, rect.left + tick.at * rect.width, bottom + 9);
  }
  context.textBaseline = "middle";
  context.textAlign = "right";
  for (const tick of y.ticks) {
    if (tick.label !== undefined) context.fillText(tick.label, rect.left - 9, bottom - tick.at * rect.height);
  }

  if (options.titles === false) return;
  // Axis titles.
  context.fillStyle = theme.inkStrong;
  context.font = `600 12px ${theme.font}`;
  context.textAlign = "center";
  context.textBaseline = "alphabetic";
  context.fillText(x.title, rect.left + rect.width / 2, height - 8);
  context.save();
  context.translate(14, rect.top + rect.height / 2);
  context.rotate(-Math.PI / 2);
  context.textBaseline = "middle";
  context.fillText(y.title, 0, 0);
  context.restore();
}

/** What is under a point of the canvas, when it is over the data. */
export interface Probe {
  /** Position in the plot rectangle, 0 to 1, y upward. */
  fx: number;
  fy: number;
  /** The data values there. A histogram has no value on its y axis. */
  x: number;
  y: number | null;
  /** The number of events in the bin there. */
  count: number;
}

export function probe(frame: PlotFrame, rect: PlotRect, px: number, py: number): Probe | null {
  const fx = (px - rect.left) / rect.width;
  const fy = 1 - (py - rect.top) / rect.height;
  if (fx < 0 || fx > 1 || fy < 0 || fy > 1) return null;
  const columns = frame.header.bins[0];
  const column = Math.min(columns - 1, Math.floor(fx * columns));
  if (frame.header.kind === "histogram") {
    return { fx, fy, x: valueAt(frame.header.x, fx), y: null, count: frame.counts[column] ?? 0 };
  }
  const rows = frame.header.bins[1];
  const row = Math.min(rows - 1, Math.floor(fy * rows));
  return {
    fx,
    fy,
    x: valueAt(frame.header.x, fx),
    y: valueAt(frame.header.y, fy),
    count: frame.counts[row * columns + column] ?? 0,
  };
}
