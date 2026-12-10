import { describe, expect, it } from "vitest";
import type { Axis, GateSpec, PopulationRow } from "../src/engine/types";
import {
  bounds,
  contains,
  dragHandle,
  editsOf,
  ellipseFrom,
  freshName,
  halfAt,
  handles,
  hitTest,
  moveShape,
  type PlotGate,
  type Point,
  percentText,
  plotGates,
  quarterAt,
  rectangleFrom,
  type Shape,
  settled,
  shapeOf,
  specOf,
  strokes,
} from "../src/plot/shapes";

/** A linear axis from 0 to `max`. */
function linear(index: number, max: number): Axis {
  return { index, name: `P${index}`, scale: { type: "linear", min: 0, max }, stored: false, min: 0, max, ticks: [], curve: [0, max] };
}

/** An axis whose curve bends, as a biexponential one does. */
function bent(index: number): Axis {
  const curve = Array.from({ length: 1025 }, (_, i) => Math.sinh((i / 1024) * 8 - 2) * 100);
  return {
    index,
    name: `P${index}`,
    scale: { type: "biex", pos: 4.5, neg: 0, width_basis: -10, max_range: 262144 },
    stored: true,
    min: curve[0] as number,
    max: curve[1024] as number,
    ticks: [],
    curve,
  };
}

const axes = { x: linear(0, 1000), y: linear(1, 200) };

function row(id: number, gate: GateSpec, parent: number | null = null): PopulationRow {
  return {
    id,
    name: `G${id}`,
    parent,
    kind: gate.type === "quadrant" ? "rectangle" : gate.type === "bisector" ? "range" : gate.type,
    gate,
    inverted: false,
    parameters: [],
    count: 10,
    of_parent: 12.345,
    of_total: 1,
  };
}

const identity = (fx: number, fy: number): Point => [fx * 100, (1 - fy) * 100];
const back = (px: number, py: number): Point => [px / 100, 1 - py / 100];

describe("gates on a plot", () => {
  it("places a polygon by its data values and gives the same values back", () => {
    const spec: GateSpec = {
      type: "polygon",
      x: 0,
      y: 1,
      vertices: [
        [100, 20],
        [500, 20],
        [300, 180],
      ],
    };
    const found = shapeOf(spec, axes);
    expect(found?.flip).toBe(false);
    expect(found?.shape).toEqual({
      type: "polygon",
      points: [
        [0.1, 0.1],
        [0.5, 0.1],
        [0.3, 0.9],
      ],
    });
    expect(specOf(found?.shape as Shape, axes, { spec, flip: false })).toEqual(spec);
  });

  it("follows a bent axis there and back", () => {
    const curved = { x: bent(3), y: bent(4) };
    const spec: GateSpec = {
      type: "polygon",
      x: 3,
      y: 4,
      vertices: [
        [-50, 10],
        [4000, 900],
        [120, 20000],
      ],
    };
    const found = shapeOf(spec, curved);
    const again = specOf(found?.shape as Shape, curved, { spec, flip: false });
    if (again.type !== "polygon") throw new Error("not a polygon");
    again.vertices.forEach((vertex, index) => {
      expect(vertex[0]).toBeCloseTo(spec.vertices[index]?.[0] as number, 6);
      expect(vertex[1]).toBeCloseTo(spec.vertices[index]?.[1] as number, 6);
    });
  });

  it("turns a gate drawn on the other two axes onto this plot", () => {
    const spec: GateSpec = { type: "rectangle", x: 1, y: 0, x_range: { min: 20, max: 100 }, y_range: { min: 100, max: 400 } };
    const found = shapeOf(spec, axes);
    expect(found?.flip).toBe(true);
    expect(found?.shape).toEqual({ type: "rectangle", x: [0.1, 0.4], y: [0.1, 0.5] });
    // It is given back on its own parameters, not the plot's.
    expect(specOf(found?.shape as Shape, axes, { spec, flip: true })).toEqual({
      type: "rectangle",
      x: 1,
      y: 0,
      x_range: { min: 20, max: 100 },
      y_range: { min: 100, max: 400 },
    });
  });

  it("leaves out gates on other parameters, and range gates off a histogram", () => {
    expect(shapeOf({ type: "polygon", x: 0, y: 5, vertices: [] }, axes)).toBeNull();
    expect(shapeOf({ type: "range", x: 0, range: { min: 1, max: 2 } }, axes)).toBeNull();
    const histogram = { x: axes.x, y: null };
    expect(shapeOf({ type: "range", x: 0, range: { min: 100, max: 250 } }, histogram)?.shape).toEqual({
      type: "range",
      x: [0.1, 0.25],
    });
    expect(shapeOf({ type: "polygon", x: 0, y: 1, vertices: [] }, histogram)).toBeNull();
  });

  it("keeps an ellipse in grid units, round or tilted", () => {
    const spec: GateSpec = {
      type: "ellipse",
      x: 0,
      y: 1,
      foci: [
        [64, 64],
        [128, 128],
      ],
      distance: 128,
    };
    const found = shapeOf(spec, axes);
    const shape = found?.shape as Extract<Shape, { type: "ellipse" }>;
    expect(shape.centre).toEqual([0.375, 0.375]);
    expect(Math.hypot(shape.major[0], shape.major[1])).toBeCloseTo(0.25, 9);
    expect(shape.major[0]).toBeCloseTo(shape.major[1], 9);
    const again = specOf(shape, axes, { spec, flip: false });
    if (again.type !== "ellipse") throw new Error("not an ellipse");
    expect(again.distance).toBeCloseTo(128, 6);
    expect(again.foci[0][0]).toBeCloseTo(64, 6);
    expect(again.foci[1][1]).toBeCloseTo(128, 6);

    // One drawn in a box: as wide and as tall as the box.
    const drawn = ellipseFrom([0.2, 0.2], [0.6, 0.4]) as Extract<Shape, { type: "ellipse" }>;
    expect(drawn.centre[0]).toBeCloseTo(0.4, 9);
    expect(drawn.major[0]).toBeCloseTo(0.2, 9);
    expect(drawn.minor).toBeCloseTo(0.1, 9);
    const stored = specOf(drawn, axes);
    if (stored.type !== "ellipse") throw new Error("not an ellipse");
    expect(stored.distance).toBeCloseTo(0.4 * 256, 6);
    expect(stored.foci[0][1]).toBeCloseTo(0.3 * 256, 6);
  });

  it("stores a new rectangle and a new quadrant on the plot's axes", () => {
    expect(specOf(rectangleFrom([0.5, 0.75], [0.25, 0.25]), axes)).toEqual({
      type: "rectangle",
      x: 0,
      y: 1,
      x_range: { min: 250, max: 500 },
      y_range: { min: 50, max: 150 },
    });
    expect(specOf({ type: "quadrant", split: [0.5, 0.5] }, axes)).toEqual({ type: "quadrant", x: 0, y: 1, split: [500, 100] });
  });
});

describe("bisectors", () => {
  const low = (to: number) => ({ min: null, max: to, max_inclusive: false });
  const high = (from: number) => ({ min: from, max: null });
  const all = { min: null, max: null };
  const histogram = { x: linear(0, 1000), y: null };

  it("stores a new one across the axis it is drawn on", () => {
    expect(specOf({ type: "bisector", at: 0.4, axis: "x" }, histogram)).toEqual({ type: "bisector", x: 0, y: null, split: 400 });
    expect(specOf({ type: "bisector", at: 0.4, axis: "x" }, axes)).toEqual({ type: "bisector", x: 0, y: 1, split: 400 });
    expect(specOf({ type: "bisector", at: 0.5, axis: "y" }, axes)).toEqual({ type: "bisector", x: 1, y: 0, split: 100 });
  });

  it("shows two range gates that meet on a histogram as one gate, and moves both", () => {
    const rows = [row(1, { type: "range", x: 0, range: low(400) }), row(2, { type: "range", x: 0, range: high(400) })];
    const [gate, ...rest] = plotGates(rows, null, histogram);
    expect(rest).toHaveLength(0);
    expect(gate?.shape).toEqual({ type: "bisector", at: 0.4, axis: "x" });
    expect(gate?.parts.map((part) => part.id)).toEqual([1, 2]);
    const edits = editsOf(gate as PlotGate, { type: "bisector", at: 0.6, axis: "x" }, histogram);
    expect(edits).toEqual([
      { id: 1, gate: { type: "range", x: 0, range: low(600) } },
      { id: 2, gate: { type: "range", x: 0, range: high(600) } },
    ]);
  });

  it("shows two rectangles open along one parameter as one gate, either way round", () => {
    const halves: GateSpec[] = [
      { type: "rectangle", x: 1, y: 0, x_range: high(50), y_range: all },
      { type: "rectangle", x: 1, y: 0, x_range: low(50), y_range: all },
    ];
    // Parameter 1 is on the plot's y axis, so the line lies across the plot.
    const [gate] = plotGates(halves.map((spec, index) => row(index + 1, spec)), null, axes);
    expect(gate?.shape).toEqual({ type: "bisector", at: 0.25, axis: "y" });
    expect(gate?.parts.map((part) => part.id)).toEqual([2, 1]);
    const shape = gate?.shape as Extract<Shape, { type: "bisector" }>;
    expect(halfAt(shape, [0.5, 0.1])).toBe(0);
    expect(halfAt(shape, [0.5, 0.9])).toBe(1);
    expect(strokes(shape)).toHaveLength(1);
    expect(contains(shape, [0.9, 0.9])).toBe(true);
    const moved = moveShape(shape, 0.3, 0.25);
    expect(moved).toEqual({ type: "bisector", at: 0.5, axis: "y" });
    const edits = editsOf(gate as PlotGate, moved, axes);
    expect(edits.map((edit) => edit.gate)).toEqual([
      { type: "rectangle", x: 1, y: 0, x_range: low(100), y_range: all },
      { type: "rectangle", x: 1, y: 0, x_range: high(100), y_range: all },
    ]);
  });

  it("draws a lone half as a rectangle", () => {
    const [gate] = plotGates([row(1, { type: "rectangle", x: 0, y: 1, x_range: low(400), y_range: all })], null, axes);
    expect(gate?.shape.type).toBe("rectangle");
  });
});

describe("quadrants", () => {
  const low = (to: number) => ({ min: null, max: to, max_inclusive: false });
  const high = (from: number) => ({ min: from, max: null });
  const quarters: GateSpec[] = [
    { type: "rectangle", x: 0, y: 1, x_range: low(400), y_range: high(50) },
    { type: "rectangle", x: 0, y: 1, x_range: high(400), y_range: high(50) },
    { type: "rectangle", x: 0, y: 1, x_range: high(400), y_range: low(50) },
    { type: "rectangle", x: 0, y: 1, x_range: low(400), y_range: low(50) },
  ];

  it("shows four rectangles that meet at a point as one gate", () => {
    const rows = quarters.map((gate, index) => row(index + 1, gate));
    rows.push(row(9, { type: "rectangle", x: 0, y: 1, x_range: { min: 1, max: 2 }, y_range: { min: 1, max: 2 } }));
    const gates = plotGates(rows, null, axes);
    expect(gates).toHaveLength(2);
    const quadrant = gates.find((gate) => gate.shape.type === "quadrant") as PlotGate;
    expect(quadrant.shape).toEqual({ type: "quadrant", split: [0.4, 0.25] });
    expect(quadrant.parts.map((part) => part.id)).toEqual([1, 2, 3, 4]);
    expect(quarterAt([0.4, 0.25], [0.1, 0.9])).toBe(0);
    expect(quarterAt([0.4, 0.25], [0.9, 0.9])).toBe(1);
    expect(quarterAt([0.4, 0.25], [0.9, 0.1])).toBe(2);
    expect(quarterAt([0.4, 0.25], [0.1, 0.1])).toBe(3);
  });

  it("moves the split with four changes that keep each side's open end", () => {
    const [quadrant] = plotGates(quarters.map((gate, index) => row(index + 1, gate)), null, axes);
    const edits = editsOf(quadrant as PlotGate, { type: "quadrant", split: [0.5, 0.5] }, axes);
    expect(edits.map((edit) => edit.id)).toEqual([1, 2, 3, 4]);
    expect(edits[0]?.gate).toEqual({ type: "rectangle", x: 0, y: 1, x_range: low(500), y_range: high(100) });
    expect(edits[2]?.gate).toEqual({ type: "rectangle", x: 0, y: 1, x_range: high(500), y_range: low(100) });
  });

  it("draws three of the four as rectangles with open sides", () => {
    const gates = plotGates(quarters.slice(0, 3).map((gate, index) => row(index + 1, gate)), null, axes);
    expect(gates).toHaveLength(3);
    expect(gates.every((gate) => gate.shape.type === "rectangle")).toBe(true);
    // An open side has no handle: only the corner where the two closed sides meet.
    expect(handles((gates[0] as PlotGate).shape).map((handle) => handle.at)).toEqual([[0.4, 0.25]]);
  });

  it("shows only the gates made from the population on the plot", () => {
    const rows = [row(1, quarters[0] as GateSpec, null), row(2, quarters[1] as GateSpec, 1)];
    expect(plotGates(rows, 1, axes).map((gate) => gate.parts[0]?.id)).toEqual([2]);
    expect(plotGates(rows, null, axes).map((gate) => gate.parts[0]?.id)).toEqual([1]);
  });
});

describe("moving and reshaping", () => {
  const rectangle: Shape = { type: "rectangle", x: [0.2, 0.4], y: [0.2, 0.6] };

  it("moves a shape and stops it at the edge of the plot", () => {
    expect(moveShape(rectangle, 0.1, -0.1)).toEqual({ type: "rectangle", x: [0.30000000000000004, 0.5], y: [0.1, 0.5] });
    const stopped = moveShape(rectangle, 5, -5) as Extract<Shape, { type: "rectangle" }>;
    expect(stopped.x[1]).toBeCloseTo(1, 9);
    expect(stopped.y[0]).toBeCloseTo(0, 9);
    expect(stopped.x[1] - stopped.x[0]).toBeCloseTo(0.2, 9);
    // A range moves along its axis only.
    expect(moveShape({ type: "range", x: [0.1, 0.2] }, 0.1, 0.5)).toEqual({ type: "range", x: [0.2, 0.30000000000000004] });
  });

  it("reshapes a rectangle by a corner or a side, and puts crossed sides in order", () => {
    expect(dragHandle(rectangle, "x1y1", [0.8, 0.9])).toEqual({ type: "rectangle", x: [0.2, 0.8], y: [0.2, 0.9] });
    expect(dragHandle(rectangle, "y0", [0.99, 0.05])).toEqual({ type: "rectangle", x: [0.2, 0.4], y: [0.05, 0.6] });
    const crossed = dragHandle(rectangle, "x0", [0.7, 0.3]);
    expect(settled(crossed)).toEqual({ type: "rectangle", x: [0.4, 0.7], y: [0.2, 0.6] });
    expect(handles(rectangle)).toHaveLength(8);
  });

  it("moves one corner of a polygon and keeps it on the plot", () => {
    const polygon: Shape = {
      type: "polygon",
      points: [
        [0.1, 0.1],
        [0.5, 0.1],
        [0.3, 0.5],
      ],
    };
    const changed = dragHandle(polygon, "v2", [0.4, 1.7]) as Extract<Shape, { type: "polygon" }>;
    expect(changed.points[2]).toEqual([0.4, 1]);
    expect(changed.points[0]).toEqual([0.1, 0.1]);
  });

  it("turns and stretches an ellipse by the ends of its axes", () => {
    const ellipse: Shape = { type: "ellipse", centre: [0.5, 0.5], major: [0.2, 0], minor: 0.1 };
    const turned = dragHandle(ellipse, "a+", [0.5, 0.8]) as Extract<Shape, { type: "ellipse" }>;
    expect(turned.major[0]).toBeCloseTo(0, 9);
    expect(turned.major[1]).toBeCloseTo(0.3, 9);
    const widened = dragHandle(ellipse, "b-", [0.9, 0.25]) as Extract<Shape, { type: "ellipse" }>;
    expect(widened.minor).toBeCloseTo(0.25, 9);
    // Wider than long: the axes swap, and the outline stays the same.
    const swapped = settled(widened) as Extract<Shape, { type: "ellipse" }>;
    expect(Math.hypot(swapped.major[0], swapped.major[1])).toBeCloseTo(0.25, 9);
    expect(swapped.minor).toBeCloseTo(0.2, 9);
    expect(bounds(swapped).x[1]).toBeCloseTo(bounds(widened).x[1], 6);
    expect(bounds(swapped).y[1]).toBeCloseTo(bounds(widened).y[1], 6);
  });

  it("knows what is inside each shape", () => {
    expect(contains(rectangle, [0.3, 0.3])).toBe(true);
    expect(contains(rectangle, [0.5, 0.3])).toBe(false);
    expect(contains({ type: "rectangle", x: [Number.NEGATIVE_INFINITY, 0.4], y: [0.2, Number.POSITIVE_INFINITY] }, [0, 1])).toBe(true);
    const ellipse: Shape = { type: "ellipse", centre: [0.5, 0.5], major: [0.2, 0], minor: 0.1 };
    expect(contains(ellipse, [0.65, 0.5])).toBe(true);
    expect(contains(ellipse, [0.5, 0.65])).toBe(false);
    expect(contains({ type: "range", x: [0.2, 0.3] }, [0.25, 0.01])).toBe(true);
    expect(strokes({ type: "range", x: [0.2, 0.3] })).toHaveLength(3);
  });
});

describe("picking", () => {
  const gate = (id: number, shape: Shape): PlotGate => ({
    parts: [{ id, name: `G${id}`, percent: 1, spec: { type: "polygon", x: 0, y: 1, vertices: [] } }],
    shape,
    flip: false,
    inverted: false,
  });
  const large = gate(1, { type: "rectangle", x: [0.1, 0.9], y: [0.1, 0.9] });
  const small = gate(2, { type: "rectangle", x: [0.4, 0.6], y: [0.4, 0.6] });
  const quadrant = gate(3, { type: "quadrant", split: [0.3, 0.3] });
  const all = [large, small, quadrant];

  it("takes the smallest gate the pointer is inside, and a quadrant last", () => {
    expect(hitTest(all, null, [50, 50], identity, back)).toEqual({ gate: small, on: "inside" });
    expect(hitTest(all, null, [20, 20], identity, back)).toEqual({ gate: large, on: "inside" });
    expect(hitTest(all, null, [5, 5], identity, back)).toEqual({ gate: quadrant, on: "inside" });
    expect(hitTest([large, small], null, [5, 5], identity, back)).toBeNull();
  });

  it("takes a line before an inside, and the picked gate's handles before both", () => {
    expect(hitTest(all, null, [50, 12], identity, back)).toEqual({ gate: large, on: "edge" });
    expect(hitTest(all, null, [30, 80], identity, back)).toEqual({ gate: quadrant, on: "edge" });
    expect(hitTest(all, small, [42, 58], identity, back)).toEqual({ gate: small, on: "handle", key: "x0y0" });
    // Without being picked, the same point is on the gate's line.
    expect(hitTest(all, null, [42, 58], identity, back)).toEqual({ gate: small, on: "edge" });
  });
});

describe("words", () => {
  it("writes a percent as FlowJo does", () => {
    expect(percentText(62.4321)).toBe("62.4%");
    expect(percentText(5.126)).toBe("5.13%");
    expect(percentText(0.0512)).toBe("0.05%");
    expect(percentText(100)).toBe("100%");
    expect(percentText(null)).toBe("");
  });

  it("finds a name no sibling has", () => {
    expect(freshName("A subset", [])).toBe("A subset");
    expect(freshName("A subset", ["A subset", "A subset-1"])).toBe("A subset-2");
  });
});
