// Gates as they lie on a plot. The engine stores a gate in data units (an
// ellipse in grid units); a plot works in positions, 0 to 1 along each axis
// as drawn, y upward. This file turns one into the other along the axes'
// curves and holds the geometry of drawing, picking, moving and reshaping.
// Nothing here touches a canvas, so all of it is tested without a browser.

import type { Axis, GateSpec, PopulationRow, Span } from "../engine/types";
import { positionOf, valueAt } from "./axes";

/** A point of the plot: positions along x and y, 0 to 1, y upward. */
export type Point = readonly [number, number];

/** A gate's outline in positions. A rectangle's side is infinite where it has no limit. */
export type Shape =
  | { type: "polygon"; points: Point[] }
  | { type: "rectangle"; x: [number, number]; y: [number, number] }
  /** `major` runs from the centre to one end of an axis; `minor` is half the width across it. */
  | { type: "ellipse"; centre: Point; major: Point; minor: number }
  | { type: "quadrant"; split: Point }
  | { type: "range"; x: [number, number] }
  /** Two halves split by a line across the plot: at `at` along x (a vertical line) or along y. */
  | { type: "bisector"; at: number; axis: "x" | "y" };

export interface PlotAxes {
  x: Axis;
  /** Null on a histogram. */
  y: Axis | null;
}

/** One population of a gate on the plot. A quadrant has four, a bisector two. */
export interface GatePart {
  id: number;
  name: string;
  /** Percent of the parent's events, or null when it cannot be counted. */
  percent: number | null;
  spec: GateSpec;
}

export interface PlotGate {
  /**
   * The gate's populations: one, a quadrant's four in the order upper
   * left, upper right, lower right, lower left, or a bisector's two, the
   * low side first (left, or below).
   */
  parts: GatePart[];
  shape: Shape;
  /** True when the gate's own x parameter is on the plot's y axis. */
  flip: boolean;
  inverted: boolean;
}

/** How far past the plot's edge a side without a limit is drawn. */
const BEYOND = 0.5;
/** Where along the height of a histogram a range gate's bar lies. */
export const RANGE_BAR = 0.9;
/** A grid unit is 1/256 of an axis as drawn: the unit an ellipse is stored in. */
const GRID = 256;
const TINY = 1e-6;

const clamp = (value: number, low: number, high: number): number => Math.min(high, Math.max(low, value));
const clampPoint = (point: Point): Point => [clamp(point[0], 0, 1), clamp(point[1], 0, 1)];
const ordered = (pair: readonly [number, number]): [number, number] =>
  pair[0] <= pair[1] ? [pair[0], pair[1]] : [pair[1], pair[0]];
const drawn = (position: number): number => clamp(position, -BEYOND, 1 + BEYOND);

// ---- between the engine's gates and shapes ----

/** Which way round a gate lies on these axes, or null when it is not on them. */
function placed(spec: GateSpec, axes: PlotAxes): { flip: boolean } | null {
  if (spec.type === "bisector") return null;
  if (spec.type === "range") return axes.y === null && spec.x === axes.x.index ? { flip: false } : null;
  if (axes.y === null) return null;
  if (spec.x === axes.x.index && spec.y === axes.y.index) return { flip: false };
  if (spec.x === axes.y.index && spec.y === axes.x.index) return { flip: true };
  return null;
}

function spanPositions(span: Span, axis: Axis): [number, number] {
  return [
    span.min === null || span.min === undefined ? Number.NEGATIVE_INFINITY : positionOf(axis, span.min),
    span.max === null || span.max === undefined ? Number.POSITIVE_INFINITY : positionOf(axis, span.max),
  ];
}

/** A stored gate as a shape on these axes, or null when it is on other parameters. */
export function shapeOf(spec: GateSpec, axes: PlotAxes): { shape: Shape; flip: boolean } | null {
  const place = placed(spec, axes);
  if (place === null) return null;
  const { flip } = place;
  if (spec.type === "range") return { shape: { type: "range", x: spanPositions(spec.range, axes.x) }, flip };
  if (spec.type === "bisector") return null;
  const y = axes.y as Axis;
  switch (spec.type) {
    case "polygon":
      return {
        shape: {
          type: "polygon",
          points: spec.vertices.map(
            ([a, b]): Point => (flip ? [positionOf(axes.x, b), positionOf(y, a)] : [positionOf(axes.x, a), positionOf(y, b)]),
          ),
        },
        flip,
      };
    case "rectangle":
      return {
        shape: {
          type: "rectangle",
          x: spanPositions(flip ? spec.y_range : spec.x_range, axes.x),
          y: spanPositions(flip ? spec.x_range : spec.y_range, y),
        },
        flip,
      };
    case "ellipse": {
      const at = ([a, b]: [number, number]): Point => (flip ? [b / GRID, a / GRID] : [a / GRID, b / GRID]);
      const [first, second] = [at(spec.foci[0]), at(spec.foci[1])];
      const centre: Point = [(first[0] + second[0]) / 2, (first[1] + second[1]) / 2];
      const half: Point = [(second[0] - first[0]) / 2, (second[1] - first[1]) / 2];
      const between = Math.hypot(half[0], half[1]);
      const long = spec.distance / 2 / GRID;
      const major: Point = between > TINY ? [(half[0] / between) * long, (half[1] / between) * long] : [long, 0];
      return {
        shape: { type: "ellipse", centre, major, minor: Math.sqrt(Math.max(0, long * long - between * between)) },
        flip,
      };
    }
    case "quadrant":
      return {
        shape: {
          type: "quadrant",
          split: flip
            ? [positionOf(axes.x, spec.split[1]), positionOf(y, spec.split[0])]
            : [positionOf(axes.x, spec.split[0]), positionOf(y, spec.split[1])],
        },
        flip,
      };
  }
}

function spanOf(ends: readonly [number, number], axis: Axis, like?: Span): Span {
  const [low, high] = ordered(ends);
  return {
    min: Number.isFinite(low) ? valueAt(axis, low) : null,
    max: Number.isFinite(high) ? valueAt(axis, high) : null,
    ...(like?.max_inclusive === false ? { max_inclusive: false } : {}),
  };
}

/** The two foci and the string length of an ellipse, in grid units. */
function ellipseFoci(shape: Extract<Shape, { type: "ellipse" }>): { foci: [Point, Point]; distance: number } {
  const length = Math.hypot(shape.major[0], shape.major[1]);
  // Either axis may be the longer one while it is being reshaped.
  const along: Point = length > TINY ? [shape.major[0] / length, shape.major[1] / length] : [1, 0];
  const [long, short, unit]: [number, number, Point] =
    length >= shape.minor ? [length, shape.minor, along] : [shape.minor, length, [-along[1], along[0]]];
  const between = Math.sqrt(Math.max(0, long * long - short * short));
  const focus = (sign: number): Point => [
    (shape.centre[0] + sign * unit[0] * between) * GRID,
    (shape.centre[1] + sign * unit[1] * between) * GRID,
  ];
  return { foci: [focus(-1), focus(1)], distance: 2 * long * GRID };
}

/**
 * A shape as a gate for the engine. `like` is the gate it came from, whose
 * parameters and which way round it lies are kept; a new gate lies on the
 * plot's own axes.
 */
export function specOf(shape: Shape, axes: PlotAxes, like?: { spec: GateSpec; flip: boolean }): GateSpec {
  const flip = like?.flip ?? false;
  if (shape.type === "bisector") {
    // The split parameter is the gate's x, whichever axis of the plot it is on.
    if (shape.axis === "y" && axes.y !== null) {
      return { type: "bisector", x: axes.y.index, y: axes.x.index, split: valueAt(axes.y, shape.at) };
    }
    return { type: "bisector", x: axes.x.index, y: axes.y?.index ?? null, split: valueAt(axes.x, shape.at) };
  }
  if (shape.type === "range") {
    const old = like?.spec.type === "range" ? like.spec.range : undefined;
    return { type: "range", x: like?.spec.x ?? axes.x.index, range: spanOf(shape.x, axes.x, old) };
  }
  const yAxis = axes.y;
  if (yAxis === null) throw new Error("A histogram takes range gates only.");
  // The gate's own parameters, whichever axis of the plot each is on.
  const x = like !== undefined ? like.spec.x : axes.x.index;
  const y = like !== undefined && like.spec.type !== "range" && like.spec.type !== "bisector" ? like.spec.y : yAxis.index;
  const data = (point: Point): [number, number] => {
    const across = valueAt(axes.x, point[0]);
    const up = valueAt(yAxis, point[1]);
    return flip ? [up, across] : [across, up];
  };
  switch (shape.type) {
    case "polygon":
      return { type: "polygon", x, y, vertices: shape.points.map(data) };
    case "rectangle": {
      const old = like?.spec.type === "rectangle" ? like.spec : undefined;
      const across = (span?: Span) => spanOf(shape.x, axes.x, span);
      const up = (span?: Span) => spanOf(shape.y, yAxis, span);
      return flip
        ? { type: "rectangle", x, y, x_range: up(old?.x_range), y_range: across(old?.y_range) }
        : { type: "rectangle", x, y, x_range: across(old?.x_range), y_range: up(old?.y_range) };
    }
    case "ellipse": {
      const { foci, distance } = ellipseFoci(shape);
      const grid = (point: Point): [number, number] => (flip ? [point[1], point[0]] : [point[0], point[1]]);
      return { type: "ellipse", x, y, foci: [grid(foci[0]), grid(foci[1])], distance };
    }
    case "quadrant":
      return { type: "quadrant", x, y, split: data(shape.split) };
  }
}

/** The one end of a span that has exactly one, and which end it is. */
function oneEnd(span: Span): { at: number; high: boolean } | null {
  const low = span.min ?? null;
  const high = span.max ?? null;
  if ((low === null) === (high === null)) return null;
  return low === null ? { at: high as number, high: false } : { at: low, high: true };
}

const open = (span: Span): boolean => (span.min ?? null) === null && (span.max ?? null) === null;

/**
 * The half of a bisector a gate is: a range with one end, or a rectangle
 * open along one of its parameters with one end on the other. `along` says
 * which span holds the split: the range, or the rectangle's x or y.
 */
function bisectorHalf(spec: GateSpec): { along: "range" | "x" | "y"; at: number; high: boolean } | null {
  if (spec.type === "range") {
    const end = oneEnd(spec.range);
    return end === null ? null : { along: "range", ...end };
  }
  if (spec.type !== "rectangle") return null;
  if (open(spec.y_range)) {
    const end = oneEnd(spec.x_range);
    return end === null ? null : { along: "x", ...end };
  }
  if (open(spec.x_range)) {
    const end = oneEnd(spec.y_range);
    return end === null ? null : { along: "y", ...end };
  }
  return null;
}

/** The span of a bisector's half that holds the split moved to `to`. */
function movedHalf(spec: GateSpec, to: number): GateSpec {
  const moved = (span: Span): Span =>
    span.min === null || span.min === undefined ? { ...span, min: null, max: to } : { ...span, min: to, max: null };
  if (spec.type === "range") return { ...spec, range: moved(spec.range) };
  if (spec.type !== "rectangle") return spec;
  return open(spec.y_range) ? { ...spec, x_range: moved(spec.x_range) } : { ...spec, y_range: moved(spec.y_range) };
}

/**
 * The changes that move a gate to `shape`: one for most gates, four for a
 * quadrant, whose rectangles all meet at the split.
 */
export function editsOf(gate: PlotGate, shape: Shape, axes: PlotAxes): { id: number; gate: GateSpec }[] {
  if (shape.type === "bisector") {
    const axis = shape.axis === "y" ? axes.y : axes.x;
    if (axis === null) return [];
    const to = valueAt(axis, shape.at);
    return gate.parts.map((part) => ({ id: part.id, gate: movedHalf(part.spec, to) }));
  }
  if (shape.type !== "quadrant") {
    return gate.parts.map((part) => ({ id: part.id, gate: specOf(shape, axes, { spec: part.spec, flip: gate.flip }) }));
  }
  if (axes.y === null) return [];
  const across = valueAt(axes.x, shape.split[0]);
  const up = valueAt(axes.y, shape.split[1]);
  const moved = (span: Span, to: number): Span =>
    span.min === null || span.min === undefined ? { ...span, min: null, max: to } : { ...span, min: to, max: null };
  return gate.parts.flatMap((part) => {
    if (part.spec.type !== "rectangle") return [];
    const [onX, onY] = gate.flip ? [up, across] : [across, up];
    return [
      {
        id: part.id,
        gate: { ...part.spec, x_range: moved(part.spec.x_range, onX), y_range: moved(part.spec.y_range, onY) },
      },
    ];
  });
}

/** The corner of a quadrant a rectangle is, when one side of each of its spans has no limit. */
function quadrantCorner(spec: GateSpec): { x: number; y: number; right: boolean; upper: boolean } | null {
  if (spec.type !== "rectangle") return null;
  const x = oneEnd(spec.x_range);
  const y = oneEnd(spec.y_range);
  return x === null || y === null ? null : { x: x.at, y: y.at, right: x.high, upper: y.high };
}

/**
 * The gates to draw on a plot: the populations gated straight from `parent`
 * whose gate is on the plot's parameters. Four rectangles that meet at one
 * point and cover the plot are one quadrant gate; two halves that meet at
 * one line and cover the plot are one bisector.
 */
export function plotGates(populations: readonly PopulationRow[], parent: number | null, axes: PlotAxes): PlotGate[] {
  const gates: PlotGate[] = [];
  // Rectangles that could be a quarter of a quadrant, by their meeting point.
  const quarters = new Map<string, { slot: number; row: PopulationRow; shape: Shape; flip: boolean }[]>();
  // Halves that could make a bisector, by the line they meet at.
  const halves = new Map<string, { slot: number; row: PopulationRow; shape: Shape; flip: boolean; axis: "x" | "y" }[]>();
  for (const row of populations) {
    if (row.parent !== parent || row.gate === null) continue;
    const found = shapeOf(row.gate, axes);
    if (found === null) continue;
    const half = row.inverted ? null : bisectorHalf(row.gate);
    if (half !== null) {
      // The line is vertical when the split parameter is on the plot's x axis.
      const axis: "x" | "y" = half.along === "range" || (half.along === "x") !== found.flip ? "x" : "y";
      const slot = half.high ? 1 : 0;
      const key = `${found.flip}|${half.along}|${half.at}`;
      const group = halves.get(key) ?? [];
      if (!group.some((other) => other.slot === slot)) {
        group.push({ slot, row, ...found, axis });
        halves.set(key, group);
        continue;
      }
    }
    const corner = row.inverted ? null : quadrantCorner(row.gate);
    if (corner !== null) {
      const right = found.flip ? corner.upper : corner.right;
      const upper = found.flip ? corner.right : corner.upper;
      const slot = upper ? (right ? 1 : 0) : right ? 2 : 3;
      const key = `${found.flip}|${corner.x}|${corner.y}`;
      const group = quarters.get(key) ?? [];
      if (!group.some((quarter) => quarter.slot === slot)) {
        group.push({ slot, row, ...found });
        quarters.set(key, group);
        continue;
      }
    }
    gates.push({ parts: [partOf(row)], shape: found.shape, flip: found.flip, inverted: row.inverted });
  }
  for (const group of halves.values()) {
    const first = group[0];
    if (first === undefined) continue;
    if (group.length < 2) {
      gates.push({ parts: [partOf(first.row)], shape: first.shape, flip: first.flip, inverted: false });
      continue;
    }
    const ends: readonly [number, number] =
      first.shape.type === "rectangle"
        ? first.axis === "x"
          ? first.shape.x
          : first.shape.y
        : first.shape.type === "range"
          ? first.shape.x
          : [0, 0];
    gates.push({
      parts: [...group].sort((a, b) => a.slot - b.slot).map((half) => partOf(half.row)),
      shape: { type: "bisector", at: Number.isFinite(ends[0]) ? ends[0] : ends[1], axis: first.axis },
      flip: first.flip,
      inverted: false,
    });
  }
  for (const group of quarters.values()) {
    const first = group[0];
    if (first === undefined) continue;
    if (group.length < 4 || first.shape.type !== "rectangle") {
      for (const quarter of group) {
        gates.push({ parts: [partOf(quarter.row)], shape: quarter.shape, flip: quarter.flip, inverted: false });
      }
      continue;
    }
    const finite = (ends: readonly [number, number]) => (Number.isFinite(ends[0]) ? ends[0] : ends[1]);
    gates.push({
      parts: [...group].sort((a, b) => a.slot - b.slot).map((quarter) => partOf(quarter.row)),
      shape: { type: "quadrant", split: [finite(first.shape.x), finite(first.shape.y)] },
      flip: first.flip,
      inverted: false,
    });
  }
  return gates;
}

function partOf(row: PopulationRow): GatePart {
  return { id: row.id, name: row.name, percent: row.of_parent, spec: row.gate as GateSpec };
}

/** The half of a bisector a point is in: 0 the low side (left, or below), 1 the high side. */
export function halfAt(shape: Extract<Shape, { type: "bisector" }>, point: Point): number {
  return point[shape.axis === "x" ? 0 : 1] >= shape.at ? 1 : 0;
}

/** The part of a quadrant a point is in: 0 upper left, 1 upper right, 2 lower right, 3 lower left. */
export function quarterAt(split: Point, point: Point): number {
  const right = point[0] >= split[0];
  return point[1] >= split[1] ? (right ? 1 : 0) : right ? 2 : 3;
}

// ---- drawing a new gate ----

export function rectangleFrom(from: Point, to: Point): Shape {
  const [a, b] = [clampPoint(from), clampPoint(to)];
  return { type: "rectangle", x: ordered([a[0], b[0]]), y: ordered([a[1], b[1]]) };
}

/** The ellipse that fills the box dragged from one corner to the other. */
export function ellipseFrom(from: Point, to: Point): Shape {
  const [a, b] = [clampPoint(from), clampPoint(to)];
  const wide = Math.abs(b[0] - a[0]) / 2;
  const tall = Math.abs(b[1] - a[1]) / 2;
  return {
    type: "ellipse",
    centre: [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2],
    major: wide >= tall ? [wide, 0] : [0, tall],
    minor: Math.min(wide, tall),
  };
}

export function rangeFrom(from: Point, to: Point): Shape {
  return { type: "range", x: ordered([clamp(from[0], 0, 1), clamp(to[0], 0, 1)]) };
}

// ---- outlines, handles and picking ----

export interface Stroke {
  points: Point[];
  closed: boolean;
}

/** Points around an ellipse. */
function ellipsePoints(shape: Extract<Shape, { type: "ellipse" }>, count = 96): Point[] {
  const length = Math.hypot(shape.major[0], shape.major[1]);
  const across: Point = length > TINY ? [-shape.major[1] / length, shape.major[0] / length] : [0, 1];
  const points: Point[] = [];
  for (let i = 0; i < count; i++) {
    const angle = (i / count) * Math.PI * 2;
    const along = Math.cos(angle);
    const side = Math.sin(angle) * shape.minor;
    points.push([
      shape.centre[0] + shape.major[0] * along + across[0] * side,
      shape.centre[1] + shape.major[1] * along + across[1] * side,
    ]);
  }
  return points;
}

/** The lines that draw a shape. A side without a limit runs off the plot. */
export function strokes(shape: Shape): Stroke[] {
  switch (shape.type) {
    case "polygon":
      return [{ points: shape.points, closed: true }];
    case "rectangle": {
      const [left, right] = ordered(shape.x).map(drawn) as [number, number];
      const [low, high] = ordered(shape.y).map(drawn) as [number, number];
      return [
        {
          points: [
            [left, low],
            [right, low],
            [right, high],
            [left, high],
          ],
          closed: true,
        },
      ];
    }
    case "ellipse":
      return [{ points: ellipsePoints(shape), closed: true }];
    case "quadrant":
      return [
        {
          points: [
            [shape.split[0], -BEYOND],
            [shape.split[0], 1 + BEYOND],
          ],
          closed: false,
        },
        {
          points: [
            [-BEYOND, shape.split[1]],
            [1 + BEYOND, shape.split[1]],
          ],
          closed: false,
        },
      ];
    case "bisector":
      return [
        {
          points:
            shape.axis === "x"
              ? [
                  [shape.at, -BEYOND],
                  [shape.at, 1 + BEYOND],
                ]
              : [
                  [-BEYOND, shape.at],
                  [1 + BEYOND, shape.at],
                ],
          closed: false,
        },
      ];
    case "range": {
      const [left, right] = ordered(shape.x).map(drawn) as [number, number];
      return [
        {
          points: [
            [left, 0],
            [left, 1],
          ],
          closed: false,
        },
        {
          points: [
            [right, 0],
            [right, 1],
          ],
          closed: false,
        },
        {
          points: [
            [left, RANGE_BAR],
            [right, RANGE_BAR],
          ],
          closed: false,
        },
      ];
    }
  }
}

/** The box around a shape. A side without a limit is infinite; a quadrant has no box. */
export function bounds(shape: Shape): { x: [number, number]; y: [number, number] } {
  const everything: [number, number] = [Number.NEGATIVE_INFINITY, Number.POSITIVE_INFINITY];
  switch (shape.type) {
    case "rectangle":
      return { x: ordered(shape.x), y: ordered(shape.y) };
    case "range":
      return { x: ordered(shape.x), y: [0, 1] };
    case "quadrant":
    case "bisector":
      return { x: everything, y: everything };
    default: {
      const points = shape.type === "polygon" ? shape.points : ellipsePoints(shape);
      const xs = points.map((point) => point[0]);
      const ys = points.map((point) => point[1]);
      return { x: [Math.min(...xs), Math.max(...xs)], y: [Math.min(...ys), Math.max(...ys)] };
    }
  }
}

function insidePolygon(points: readonly Point[], [x, y]: Point): boolean {
  let inside = false;
  for (let i = 0, j = points.length - 1; i < points.length; j = i++) {
    const [ax, ay] = points[i] as Point;
    const [bx, by] = points[j] as Point;
    if (ay > y !== by > y && x < ((bx - ax) * (y - ay)) / (by - ay) + ax) inside = !inside;
  }
  return inside;
}

/** Whether a point of the plot is inside a shape, as the shape is drawn. */
export function contains(shape: Shape, point: Point): boolean {
  switch (shape.type) {
    case "polygon":
      return insidePolygon(shape.points, point);
    case "ellipse":
      return insidePolygon(ellipsePoints(shape), point);
    case "quadrant":
    case "bisector":
      return true;
    default: {
      const box = bounds(shape);
      return point[0] >= box.x[0] && point[0] <= box.x[1] && point[1] >= box.y[0] && point[1] <= box.y[1];
    }
  }
}

export interface Handle {
  key: string;
  at: Point;
}

/** The points a shape is reshaped by. */
export function handles(shape: Shape): Handle[] {
  switch (shape.type) {
    case "polygon":
      return shape.points.map((at, index) => ({ key: `v${index}`, at }));
    case "rectangle": {
      const found: Handle[] = [];
      const middle = (ends: readonly [number, number]) => (ends[0] + ends[1]) / 2;
      for (const i of [0, 1] as const) {
        for (const j of [0, 1] as const) {
          if (Number.isFinite(shape.x[i]) && Number.isFinite(shape.y[j])) {
            found.push({ key: `x${i}y${j}`, at: [shape.x[i], shape.y[j]] });
          }
        }
        // The middle of a side, where the side has two ends.
        if (Number.isFinite(shape.x[i]) && Number.isFinite(middle(shape.y))) {
          found.push({ key: `x${i}`, at: [shape.x[i], middle(shape.y)] });
        }
        if (Number.isFinite(shape.y[i]) && Number.isFinite(middle(shape.x))) {
          found.push({ key: `y${i}`, at: [middle(shape.x), shape.y[i]] });
        }
      }
      return found;
    }
    case "ellipse": {
      const length = Math.hypot(shape.major[0], shape.major[1]);
      const across: Point = length > TINY ? [-shape.major[1] / length, shape.major[0] / length] : [0, 1];
      const at = (vector: Point, sign: number): Point => [
        shape.centre[0] + vector[0] * sign,
        shape.centre[1] + vector[1] * sign,
      ];
      const side: Point = [across[0] * shape.minor, across[1] * shape.minor];
      return [
        { key: "a+", at: at(shape.major, 1) },
        { key: "a-", at: at(shape.major, -1) },
        { key: "b+", at: at(side, 1) },
        { key: "b-", at: at(side, -1) },
      ];
    }
    case "quadrant":
      return [{ key: "split", at: shape.split }];
    case "bisector":
      return [{ key: "split", at: shape.axis === "x" ? [shape.at, 0.5] : [0.5, shape.at] }];
    case "range":
      return shape.x.flatMap((at, index) => (Number.isFinite(at) ? [{ key: `x${index}`, at: [at, RANGE_BAR] as Point }] : []));
  }
}

/** The shape with one of its handles dragged to a point. */
export function dragHandle(shape: Shape, key: string, to: Point): Shape {
  const at = clampPoint(to);
  switch (shape.type) {
    case "polygon": {
      const index = Number(key.slice(1));
      return { ...shape, points: shape.points.map((point, i) => (i === index ? at : point)) };
    }
    case "rectangle": {
      const x: [number, number] = [shape.x[0], shape.x[1]];
      const y: [number, number] = [shape.y[0], shape.y[1]];
      const xi = key.indexOf("x");
      const yi = key.indexOf("y");
      if (xi >= 0) x[Number(key[xi + 1]) as 0 | 1] = at[0];
      if (yi >= 0) y[Number(key[yi + 1]) as 0 | 1] = at[1];
      return { type: "rectangle", x, y };
    }
    case "ellipse": {
      const sign = key.endsWith("-") ? -1 : 1;
      const out: Point = [(to[0] - shape.centre[0]) * sign, (to[1] - shape.centre[1]) * sign];
      if (key.startsWith("a")) return Math.hypot(out[0], out[1]) > TINY ? { ...shape, major: out } : shape;
      const length = Math.hypot(shape.major[0], shape.major[1]);
      if (length <= TINY) return shape;
      const across: Point = [-shape.major[1] / length, shape.major[0] / length];
      return { ...shape, minor: Math.max(TINY, Math.abs(out[0] * across[0] + out[1] * across[1])) };
    }
    case "quadrant":
      return { type: "quadrant", split: at };
    case "bisector":
      return { ...shape, at: shape.axis === "x" ? at[0] : at[1] };
    case "range": {
      const x: [number, number] = [shape.x[0], shape.x[1]];
      x[Number(key[1]) as 0 | 1] = at[0];
      return { type: "range", x };
    }
  }
}

/** The shape moved, held back where a finite side would leave the plot. */
export function moveShape(shape: Shape, dx: number, dy: number): Shape {
  const box =
    shape.type === "quadrant"
      ? { x: [shape.split[0], shape.split[0]], y: [shape.split[1], shape.split[1]] }
      : shape.type === "bisector"
        ? { x: [shape.at, shape.at], y: [shape.at, shape.at] }
        : shape.type === "ellipse"
        ? { x: [shape.centre[0], shape.centre[0]], y: [shape.centre[1], shape.centre[1]] }
        : bounds(shape);
  const held = (delta: number, [low, high]: readonly number[]): number => {
    let by = delta;
    if (Number.isFinite(low as number)) by = Math.max(by, Math.min(0, -(low as number)));
    if (Number.isFinite(high as number)) by = Math.min(by, Math.max(0, 1 - (high as number)));
    return by;
  };
  const x = held(dx, box.x);
  const y = shape.type === "range" ? 0 : held(dy, box.y);
  const shift = (point: Point): Point => [point[0] + x, point[1] + y];
  switch (shape.type) {
    case "polygon":
      return { ...shape, points: shape.points.map(shift) };
    case "rectangle":
      return { type: "rectangle", x: [shape.x[0] + x, shape.x[1] + x], y: [shape.y[0] + y, shape.y[1] + y] };
    case "ellipse":
      return { ...shape, centre: shift(shape.centre) };
    case "quadrant":
      return { type: "quadrant", split: shift(shape.split) };
    case "bisector":
      return { ...shape, at: shape.at + (shape.axis === "x" ? x : y) };
    case "range":
      return { type: "range", x: [shape.x[0] + x, shape.x[1] + x] };
  }
}

/** A shape as it is kept once a drag ends: sides in order, the longer axis of an ellipse first. */
export function settled(shape: Shape): Shape {
  switch (shape.type) {
    case "rectangle":
      return { type: "rectangle", x: ordered(shape.x), y: ordered(shape.y) };
    case "range":
      return { type: "range", x: ordered(shape.x) };
    case "ellipse": {
      const length = Math.hypot(shape.major[0], shape.major[1]);
      if (length >= shape.minor || length <= TINY) return shape;
      const across: Point = [(-shape.major[1] / length) * shape.minor, (shape.major[0] / length) * shape.minor];
      return { ...shape, major: across, minor: length };
    }
    default:
      return shape;
  }
}

export type Hit =
  | { gate: PlotGate; on: "handle"; key: string }
  | { gate: PlotGate; on: "edge" }
  | { gate: PlotGate; on: "inside" };

function distanceToSegment(p: Point, a: Point, b: Point): number {
  const dx = b[0] - a[0];
  const dy = b[1] - a[1];
  const length = dx * dx + dy * dy;
  const t = length === 0 ? 0 : clamp(((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length, 0, 1);
  return Math.hypot(p[0] - (a[0] + t * dx), p[1] - (a[1] + t * dy));
}

/** How near, in pixels, the pointer must be to take a handle or a line. */
export const REACH = { handle: 8, edge: 5 };

/**
 * What of the gates is under a point of the canvas. Handles of the picked
 * gate come first, then lines, then the smallest shape the point is inside;
 * a quadrant or bisector, which covers the whole plot, comes last.
 */
export function hitTest(
  gates: readonly PlotGate[],
  picked: PlotGate | null,
  at: Point,
  toPixel: (fx: number, fy: number) => Point,
  toPosition: (px: number, py: number) => Point,
): Hit | null {
  if (picked !== null) {
    for (const handle of handles(picked.shape)) {
      const [hx, hy] = toPixel(handle.at[0], handle.at[1]);
      if (Math.hypot(at[0] - hx, at[1] - hy) <= REACH.handle) return { gate: picked, on: "handle", key: handle.key };
    }
  }
  const order = picked === null ? gates : [picked, ...gates.filter((gate) => gate !== picked)];
  for (const gate of order) {
    for (const stroke of strokes(gate.shape)) {
      const points = stroke.points.map((point) => toPixel(point[0], point[1]));
      const last = stroke.closed ? points.length : points.length - 1;
      for (let i = 0; i < last; i++) {
        const near = distanceToSegment(at, points[i] as Point, points[(i + 1) % points.length] as Point);
        if (near <= REACH.edge) return { gate, on: "edge" };
      }
    }
  }
  const position = toPosition(at[0], at[1]);
  const size = (gate: PlotGate): number => {
    if (gate.shape.type === "quadrant" || gate.shape.type === "bisector") return Number.POSITIVE_INFINITY;
    const box = bounds(gate.shape);
    return (drawn(box.x[1]) - drawn(box.x[0])) * (drawn(box.y[1]) - drawn(box.y[0]));
  };
  const inside = gates.filter((gate) => contains(gate.shape, position)).sort((a, b) => size(a) - size(b))[0];
  return inside === undefined ? null : { gate: inside, on: "inside" };
}

// ---- words ----

/** A percent as FlowJo shows one: three significant digits, at most two decimals. */
export function percentText(percent: number | null): string {
  if (percent === null || !Number.isFinite(percent)) return "";
  const rounded = Number(percent.toPrecision(3));
  return `${Number(rounded.toFixed(2))}%`;
}

/** A name for a new gate that no population gated from the same parent has yet. */
export function freshName(base: string, taken: readonly string[]): string {
  if (!taken.includes(base)) return base;
  for (let i = 1; ; i++) {
    const name = `${base}-${i}`;
    if (!taken.includes(name)) return name;
  }
}
