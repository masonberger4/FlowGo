// Draws a plot on a 2D canvas. Nothing here needs a graphics card: the
// engine has already counted the events into a grid, and painting the grid
// is a few thousand pixels of work on any machine.

import type { DensityFrame } from "../engine/frame";
import type { Axis } from "../engine/types";
import { rampIndex } from "./colormap";

export interface PlotTheme {
  surface: string;
  /** Axis lines, ticks and tick labels. */
  ink: string;
  /** Axis titles. */
  inkStrong: string;
  /** Lines across the plot at labelled ticks. */
  grid: string;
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

export function plotRect(width: number, height: number): PlotRect {
  return {
    left: MARGIN.left,
    top: MARGIN.top,
    width: Math.max(1, width - MARGIN.left - MARGIN.right),
    height: Math.max(1, height - MARGIN.top - MARGIN.bottom),
  };
}

export function axisTitle(axis: Axis): string {
  return axis.label && axis.label !== axis.name ? `${axis.name} · ${axis.label}` : axis.name;
}

/** The grid as an image, one pixel per bin, the row of the highest y first. */
function densityImage(frame: DensityFrame, ramp: Uint8ClampedArray): ImageData {
  const [columns, rows] = frame.header.bins;
  const image = new ImageData(columns, rows);
  const pixels = image.data;
  const { counts } = frame;
  const peak = frame.header.peak;
  for (let row = 0; row < rows; row++) {
    const target = (rows - 1 - row) * columns * 4;
    for (let column = 0; column < columns; column++) {
      const count = counts[row * columns + column] as number;
      if (count === 0) continue; // stays transparent: the surface shows
      const from = rampIndex(count, peak) * 4;
      const to = target + column * 4;
      pixels[to] = ramp[from] as number;
      pixels[to + 1] = ramp[from + 1] as number;
      pixels[to + 2] = ramp[from + 2] as number;
      pixels[to + 3] = 255;
    }
  }
  return image;
}

/** A position that puts a one-pixel line exactly on device pixels. */
function crisp(value: number): number {
  return Math.round(value) + 0.5;
}

/**
 * Paints a density plot with its axes. `context` must already be scaled so
 * that one unit is one CSS pixel.
 */
export function paintDensity(
  context: CanvasRenderingContext2D,
  width: number,
  height: number,
  frame: DensityFrame,
  theme: PlotTheme,
): void {
  const rect = plotRect(width, height);
  const { x, y } = frame.header;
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

  // The data: the grid drawn as an image and stretched over the rectangle,
  // with hard edges so a bin looks like a bin.
  const [columns, rows] = frame.header.bins;
  const cells = new OffscreenCanvas(columns, rows);
  cells.getContext("2d")?.putImageData(densityImage(frame, theme.ramp), 0, 0);
  context.imageSmoothingEnabled = false;
  context.drawImage(cells, rect.left, rect.top, rect.width, rect.height);

  // The frame and the ticks.
  context.strokeStyle = theme.ink;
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

  // Axis titles.
  context.fillStyle = theme.inkStrong;
  context.font = `600 12px ${theme.font}`;
  context.textAlign = "center";
  context.textBaseline = "alphabetic";
  context.fillText(axisTitle(x), rect.left + rect.width / 2, height - 8);
  context.save();
  context.translate(14, rect.top + rect.height / 2);
  context.rotate(-Math.PI / 2);
  context.textBaseline = "middle";
  context.fillText(axisTitle(y), 0, 0);
  context.restore();
}

/** What is under a point of the canvas, when it is over the data. */
export interface Probe {
  /** Position in the plot rectangle, 0 to 1, y upward. */
  fx: number;
  fy: number;
  /** The values there, for a linear axis. */
  x: number | null;
  y: number | null;
  /** The number of events in the bin there. */
  count: number;
}

export function probe(frame: DensityFrame, rect: PlotRect, px: number, py: number): Probe | null {
  const fx = (px - rect.left) / rect.width;
  const fy = 1 - (py - rect.top) / rect.height;
  if (fx < 0 || fx > 1 || fy < 0 || fy > 1) return null;
  const [columns, rows] = frame.header.bins;
  const column = Math.min(columns - 1, Math.floor(fx * columns));
  const row = Math.min(rows - 1, Math.floor(fy * rows));
  const value = (axis: Axis, f: number) => (axis.scale === "linear" ? axis.min + f * (axis.max - axis.min) : null);
  return {
    fx,
    fy,
    x: value(frame.header.x, fx),
    y: value(frame.header.y, fy),
    count: frame.counts[row * columns + column] ?? 0,
  };
}
