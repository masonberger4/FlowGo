// Draws gates over a plot: their outlines, their names with the percent of
// the parent inside, and the handles of the one that is picked.

import type { PlotRect } from "./paint";
import { bounds, handles, type Point, RANGE_BAR, type Shape, strokes } from "./shapes";

export interface OverlayView {
  /** The rectangle that holds the data, in CSS pixels. */
  rect: PlotRect;
  /** From a position in the plot (0 to 1, y upward) to canvas pixels. */
  toPixel(fx: number, fy: number): [number, number];
  /** From canvas pixels to a position in the plot. */
  toPosition(px: number, py: number): [number, number];
}

export interface GateTheme {
  /** Outlines and names. */
  line: string;
  /** The inside of the picked gate, mostly clear. */
  wash: string;
  /** Behind a name, so it reads over the data. */
  plate: string;
  surface: string;
  font: string;
}

/** A gate, or one being drawn, ready to paint. */
export interface GateMark {
  shape: Shape;
  /** One per population: a quadrant has four, a shape being drawn none. */
  labels: string[];
  /** The picked gate has handles; of a quadrant, the picked part's name is marked. */
  picked: boolean;
  pickedPart?: number;
  dashed?: boolean;
}

function tracePath(context: CanvasRenderingContext2D, view: OverlayView, points: readonly Point[], closed: boolean): void {
  context.beginPath();
  points.forEach((point, index) => {
    const [px, py] = view.toPixel(point[0], point[1]);
    if (index === 0) context.moveTo(px, py);
    else context.lineTo(px, py);
  });
  if (closed) context.closePath();
}

function paintLabel(
  context: CanvasRenderingContext2D,
  view: OverlayView,
  theme: GateTheme,
  text: string,
  at: [number, number],
  align: "center" | "left" | "right",
  marked: boolean,
): void {
  if (text === "") return;
  context.font = `600 11px ${theme.font}`;
  const width = context.measureText(text).width + 10;
  const height = 17;
  const { rect } = view;
  let left = align === "center" ? at[0] - width / 2 : align === "left" ? at[0] : at[0] - width;
  left = Math.min(rect.left + rect.width - width - 2, Math.max(rect.left + 2, left));
  const top = Math.min(rect.top + rect.height - height - 2, Math.max(rect.top + 2, at[1] - height / 2));
  context.beginPath();
  context.roundRect(left, top, width, height, 4);
  context.fillStyle = marked ? theme.line : theme.plate;
  context.fill();
  context.fillStyle = marked ? theme.surface : theme.line;
  context.textAlign = "left";
  context.textBaseline = "middle";
  context.fillText(text, left + 5, top + height / 2 + 0.5);
}

function paintLabels(context: CanvasRenderingContext2D, view: OverlayView, theme: GateTheme, mark: GateMark): void {
  const { shape, labels } = mark;
  const { rect } = view;
  if (shape.type === "quadrant") {
    // One name in each corner of the plot, in the order of the parts.
    const inset = 6;
    const corners: [number, number, "left" | "right"][] = [
      [rect.left + inset, rect.top + inset + 8, "left"],
      [rect.left + rect.width - inset, rect.top + inset + 8, "right"],
      [rect.left + rect.width - inset, rect.top + rect.height - inset - 8, "right"],
      [rect.left + inset, rect.top + rect.height - inset - 8, "left"],
    ];
    labels.forEach((text, index) => {
      const corner = corners[index];
      if (corner === undefined) return;
      paintLabel(context, view, theme, text, [corner[0], corner[1]], corner[2], mark.picked && mark.pickedPart === index);
    });
    return;
  }
  if (shape.type === "bisector") {
    // One name on each side of the line, near the top (or at the side).
    const inset = 6;
    const at = shape.axis === "x" ? view.toPixel(shape.at, 0)[0] : view.toPixel(0, shape.at)[1];
    labels.forEach((text, index) => {
      const marked = mark.picked && mark.pickedPart === index;
      if (shape.axis === "x") {
        const y = rect.top + inset + 8;
        paintLabel(context, view, theme, text, [index === 0 ? at - inset : at + inset, y], index === 0 ? "right" : "left", marked);
      } else {
        const x = rect.left + rect.width - inset;
        paintLabel(context, view, theme, text, [x, index === 0 ? at + inset + 8 : at - inset - 8], "right", marked);
      }
    });
    return;
  }
  const text = labels[0];
  if (text === undefined) return;
  const box = bounds(shape);
  const clampTo = (value: number) => Math.min(1, Math.max(0, value));
  const middle = (clampTo(box.x[0]) + clampTo(box.x[1])) / 2;
  if (shape.type === "range") {
    const [px, py] = view.toPixel(middle, RANGE_BAR);
    paintLabel(context, view, theme, text, [px, py - 14], "center", mark.picked);
    return;
  }
  const [px, top] = view.toPixel(middle, clampTo(box.y[1]));
  // Above the gate where there is room, otherwise just inside its top.
  const above = top - 15 >= rect.top + 8;
  paintLabel(context, view, theme, text, [px, above ? top - 15 : top + 15], "center", mark.picked);
}

/** Paints gates, the picked one last so that its handles are on top. */
export function paintGates(
  context: CanvasRenderingContext2D,
  view: OverlayView,
  theme: GateTheme,
  marks: readonly GateMark[],
): void {
  const { rect } = view;
  const sorted = [...marks].sort((a, b) => Number(a.picked) - Number(b.picked));
  for (const mark of sorted) {
    context.save();
    context.beginPath();
    context.rect(rect.left, rect.top, rect.width, rect.height);
    context.clip();
    context.lineJoin = "round";
    context.strokeStyle = theme.line;
    context.lineWidth = mark.picked ? 2 : 1.5;
    context.setLineDash(mark.dashed ? [6, 4] : []);
    for (const stroke of strokes(mark.shape)) {
      tracePath(context, view, stroke.points, stroke.closed);
      if (stroke.closed && mark.picked) {
        context.fillStyle = theme.wash;
        context.fill();
      }
      context.stroke();
    }
    context.restore();
  }
  for (const mark of sorted) {
    paintLabels(context, view, theme, mark);
    if (!mark.picked) continue;
    context.lineWidth = 1.5;
    context.strokeStyle = theme.line;
    context.fillStyle = theme.surface;
    for (const handle of handles(mark.shape)) {
      if (handle.at[0] < -0.001 || handle.at[0] > 1.001 || handle.at[1] < -0.001 || handle.at[1] > 1.001) continue;
      const [px, py] = view.toPixel(handle.at[0], handle.at[1]);
      context.beginPath();
      context.rect(Math.round(px) - 3.5, Math.round(py) - 3.5, 7, 7);
      context.fill();
      context.stroke();
    }
  }
}

/** Paints a polygon while its corners are being placed. */
export function paintPolygonDraft(
  context: CanvasRenderingContext2D,
  view: OverlayView,
  theme: GateTheme,
  points: readonly Point[],
  pointer: Point | null,
): void {
  if (points.length === 0) return;
  context.save();
  context.strokeStyle = theme.line;
  context.lineWidth = 1.5;
  context.lineJoin = "round";
  tracePath(context, view, pointer === null ? points : [...points, pointer], false);
  context.stroke();
  if (pointer !== null && points.length >= 2) {
    // How it would close from here.
    context.setLineDash([4, 4]);
    tracePath(context, view, [pointer, points[0] as Point], false);
    context.stroke();
    context.setLineDash([]);
  }
  context.fillStyle = theme.surface;
  points.forEach((point, index) => {
    const [px, py] = view.toPixel(point[0], point[1]);
    context.beginPath();
    context.arc(px, py, index === 0 ? 4.5 : 3, 0, Math.PI * 2);
    context.fill();
    context.stroke();
  });
  context.restore();
}
