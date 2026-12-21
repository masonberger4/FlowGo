import { describe, expect, it } from "vitest";
import type { ScaleRow } from "../src/engine/types";
import { cellCycleArguments, pickDnaParameter, type CellCycleState } from "../src/state/cellCycle";

const row = (index: number, name: string, label?: string): ScaleRow =>
  ({ index, name, label, scale: { type: "linear" }, stored: false }) as unknown as ScaleRow;

describe("pickDnaParameter", () => {
  it("prefers the area of a DNA dye", () => {
    const rows = [row(0, "FSC-A"), row(1, "DAPI-H"), row(2, "DAPI-A"), row(3, "Time")];
    expect(pickDnaParameter(rows)).toBe(2);
  });

  it("finds a dye by its label", () => {
    const rows = [row(0, "FSC-A"), row(1, "BV421-A", "Hoechst 33342"), row(2, "PE-A")];
    expect(pickDnaParameter(rows)).toBe(1);
  });

  it("falls back to the first fluorescence parameter, then the first", () => {
    expect(pickDnaParameter([row(0, "FSC-A"), row(1, "SSC-A"), row(2, "FITC-A")])).toBe(2);
    expect(pickDnaParameter([row(0, "FSC-A"), row(1, "Saturated"), row(2, "Sorted"), row(3, "V1 (420)-A")])).toBe(3);
    expect(pickDnaParameter([row(0, "FSC-A")])).toBe(0);
    expect(pickDnaParameter([])).toBeNull();
  });
});

describe("cellCycleArguments", () => {
  const base = {
    sample: 4,
    population: 9,
    parameter: 2,
    model: "dean_jett_fox",
    bins: 512,
    equalCv: true,
    ratio: null,
    max: null,
  } as unknown as CellCycleState;

  it("sends only the constraints that are set", () => {
    expect(cellCycleArguments(base)).toEqual({
      sample: 4,
      population: 9,
      parameter: 2,
      model: "dean_jett_fox",
      bins: 512,
      equal_cv: true,
    });
    expect(cellCycleArguments({ ...base, ratio: 1.95, max: 200000 })).toMatchObject({ g2_g1_ratio: 1.95, max: 200000 });
  });

  it("needs a sample and a parameter", () => {
    expect(cellCycleArguments({ ...base, parameter: null })).toBeNull();
    expect(cellCycleArguments({ ...base, sample: null })).toBeNull();
  });
});
