import { describe, expect, it } from "vitest";
import type { GateSpec, PopulationRow, SampleRow } from "../src/engine/types";
import { gateSteps, wellGrid, wellOf, wellPosition } from "../src/plot/steps";

const on = (x: number, y: number) => ({ type: "polygon", x, y, vertices: [] }) as unknown as GateSpec;
const row = (id: number, parent: number | null, gate: GateSpec | null): PopulationRow =>
  ({ id, name: `P${id}`, parent, gate }) as PopulationRow;
const sample = (id: number, name: string, well: string | null = null): SampleRow => ({ id, name, well }) as SampleRow;

describe("gateSteps", () => {
  const rows = [row(1, null, on(0, 1)), row(2, 1, on(0, 2)), row(3, 2, on(3, 4)), row(4, 2, on(4, 3)), row(5, 2, on(3, 5)), row(6, 2, null)];

  it("has a plot for each gate, then the gates inside on the first one's axes", () => {
    const steps = gateSteps(rows, 2);
    expect(steps.map((step) => [step.row?.id ?? null, step.from, step.axes])).toEqual([
      [1, null, { x: 0, y: 1 }],
      [2, 1, { x: 0, y: 2 }],
      [null, 2, { x: 3, y: 4 }],
    ]);
    // The same axes the other way round count; other axes do not.
    expect(steps[2]?.gates).toEqual([3, 4]);
  });

  it("starts at the first gates, and ends where nothing is gated further", () => {
    expect(gateSteps(rows, null).map((step) => step.gates)).toEqual([[1]]);
    expect(gateSteps(rows, 3).map((step) => step.row?.id)).toEqual([1, 2, 3]);
    expect(gateSteps([], null)).toEqual([]);
  });

  it("keeps a population that no gate makes, without axes", () => {
    expect(gateSteps(rows, 6).at(-1)).toEqual({ row: rows[5], from: 2, axes: null, gates: [6] });
  });
});

describe("wells", () => {
  it("reads wells as the engine does", () => {
    expect(wellPosition("B07")).toEqual({ row: 1, column: 6 });
    expect(wellPosition("p24")).toEqual({ row: 15, column: 23 });
    for (const name of [null, "", "A0", "A25", "Q1", "A123"]) expect(wellPosition(name)).toBeNull();
    expect(wellOf(sample(1, "A01-Sample_001.fcs"))).toBe("A01");
    expect(wellOf(sample(1, "A01-Sample_001.fcs", "C3"))).toBe("C3");
    expect(wellOf(sample(1, "Blank-1.fcs"))).toBeNull();
  });

  it("cuts the plate to the rows and columns in use", () => {
    const grid = wellGrid([sample(1, "a", "B02"), sample(2, "b", "D05")]);
    expect(grid).toMatchObject({ row: 1, column: 1, rows: 3, columns: 4 });
  });

  it("has no plate when a well is missing or named twice", () => {
    expect(wellGrid([sample(1, "a", "B02"), sample(2, "b")])).toBeNull();
    expect(wellGrid([sample(1, "a", "B02"), sample(2, "b", "B2")])).toBeNull();
    expect(wellGrid([])).toBeNull();
  });
});
