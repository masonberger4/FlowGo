import { describe, expect, it } from "vitest";
import type { Axis, PopulationRow } from "../src/engine/types";
import { chosenAxes, onAxes, positionOf, scaleName, valueAt } from "../src/plot/axes";
import { childrenOf, findPath, pathOf } from "../src/state/tree";

function axis(curve: number[], type: "linear" | "log" = "linear"): Axis {
  const scale =
    type === "linear"
      ? ({ type, min: curve[0] as number, max: curve[curve.length - 1] as number } as const)
      : ({ type, offset: 1, decades: 4 } as const);
  return {
    index: 0,
    name: "B1-A",
    scale,
    stored: true,
    min: curve[0] as number,
    max: curve[curve.length - 1] as number,
    ticks: [],
    curve,
  };
}

describe("axes", () => {
  it("places values on a linear axis from its two ends", () => {
    const linear = axis([-100, 900]);
    expect(valueAt(linear, 0)).toBe(-100);
    expect(valueAt(linear, 0.5)).toBe(400);
    expect(valueAt(linear, 1)).toBe(900);
    expect(positionOf(linear, 400)).toBeCloseTo(0.5, 12);
    // Beyond the ends the line goes on.
    expect(valueAt(linear, 1.1)).toBeCloseTo(1000, 9);
    expect(positionOf(linear, -200)).toBeCloseTo(-0.1, 12);
    expect(scaleName(linear)).toBe("linear");
  });

  it("follows the curve of any other scale, both ways", () => {
    // A log axis from 1 over four decades, in 1024 steps like the engine's.
    const steps = 1024;
    const log = axis(
      Array.from({ length: steps + 1 }, (_, step) => 10 ** ((4 * step) / steps)),
      "log",
    );
    for (const value of [1, 3, 10, 250, 9999, 10000]) {
      const position = positionOf(log, value);
      // A straight line between two steps is off by far less than a pixel.
      expect(position).toBeCloseTo(Math.log10(value) / 4, 5);
      expect(valueAt(log, position)).toBeCloseTo(value, 6);
    }
    expect(positionOf(log, Number.NaN)).toBeNaN();
    expect(scaleName(log)).toBe("log");
  });
});

function population(id: number, name: string, parent: number | null): PopulationRow {
  return {
    id,
    name,
    parent,
    kind: "polygon",
    gate: null,
    inverted: false,
    parameters: [],
    count: 0,
    of_parent: null,
    of_total: null,
  };
}

describe("gating trees", () => {
  const tree = [
    population(1, "Cells", null),
    population(2, "Singlets", 1),
    population(3, "Live", 2),
    population(4, "Singlets", null),
  ];

  it("names a population by its path and finds it again", () => {
    expect(pathOf(tree, 3)).toEqual(["Cells", "Singlets", "Live"]);
    expect(pathOf(tree, 99)).toEqual([]);
    expect(findPath(tree, ["Cells", "Singlets", "Live"])).toBe(3);
    expect(findPath(tree, ["Singlets"])).toBe(4);
    expect(findPath(tree, ["Cells", "Dead"])).toBeNull();
    expect(findPath(tree, [])).toBeNull();
  });

  it("keeps a place across samples whose ids differ", () => {
    const other = [population(11, "Cells", null), population(12, "Singlets", 11)];
    expect(findPath(other, pathOf(tree, 2))).toBe(12);
    expect(findPath(other, pathOf(tree, 3))).toBeNull();
    expect(childrenOf(other, 11).map((row) => row.id)).toEqual([12]);
    expect(childrenOf(other, null).map((row) => row.id)).toEqual([11]);
  });
});

describe("the plot's axes", () => {
  const rows = ["Time", "FSC-A", "SSC-A", "B1-A"].map((name, index) => ({ index, name }));

  it("keeps remembered parameters the sample has, and starts on scatter otherwise", () => {
    expect(chosenAxes(rows, undefined)).toEqual([1, 2]);
    expect(chosenAxes(rows, ["B1-A", "Gone"])).toEqual([3, 2]);
    expect(chosenAxes([], undefined)).toBeNull();
  });

  it("knows a gate on its axes either way round, but not a histogram's on a dot plot", () => {
    expect(onAxes({ x: 1, y: 2 }, { x: 2, y: 1 })).toBe(true);
    expect(onAxes({ x: 1, y: 2 }, { x: 1, y: 3 })).toBe(false);
    expect(onAxes({ x: 1, y: null }, { x: 1, y: 2 })).toBe(false);
    expect(onAxes({ x: 1, y: null }, { x: 1, y: null })).toBe(true);
  });
});
