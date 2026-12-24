import { describe, expect, it } from "vitest";
import { measureArguments, numberingNote, START, type CellMeasureState, type ImageCheck } from "../src/state/cellMeasure";

const check: ImageCheck = {
  channels: ["SSC (Imaging)", "FSC"],
  outline: "SSC (Imaging)",
  threshold: 0.007,
  first: 1,
  numbering: "matched",
  parameter: "SSC (Imaging)-A",
  compared: 400,
  agreement: [0.02, 0.93],
  warning: null,
};

const state = (patch: Partial<CellMeasureState>): CellMeasureState => ({
  ...START,
  target: { sample: 4, population: 9, folder: "images", first: null },
  check,
  ...patch,
});

describe("numberingNote", () => {
  it("says what the numbering rests on", () => {
    expect(numberingNote(check)).toBe(
      "Image numbers start at 1. On 400 images, brightness and the file's SSC (Imaging)-A have a correlation of 0.93 when numbers start at 1, and 0.02 when they start at 0.",
    );
    expect(numberingNote({ ...check, numbering: "found", parameter: null, agreement: null })).toContain("could not be checked");
  });

  it("asks when it cannot tell", () => {
    expect(numberingNote({ ...check, numbering: "assumed", agreement: [0.1, 0.2] })).toContain("does not clearly follow SSC (Imaging)-A");
    expect(numberingNote({ ...check, numbering: "assumed", parameter: null, agreement: null })).toContain("no parameter to compare");
  });
});

describe("measureArguments", () => {
  it("measures every cell with the settled numbering", () => {
    const args = measureArguments(state({ without: ["FSC"], measures: ["size"] }));
    expect(args).toEqual({ sample: 4, folder: "images", first: 1, outline: "SSC (Imaging)", channels: ["SSC (Imaging)"], measures: ["size"] });
  });

  it("takes the population and a typed threshold", () => {
    expect(measureArguments(state({ scope: "population", threshold: 0.01 }))).toMatchObject({ population: 9, threshold: 0.01 });
  });

  it("does not run while the numbering, the threshold or the choice is open", () => {
    expect(measureArguments(state({ check: { ...check, numbering: "assumed" } }))).toBeNull();
    expect(measureArguments(state({ check: { ...check, threshold: null } }))).toBeNull();
    expect(measureArguments(state({ measures: [] }))).toBeNull();
    expect(measureArguments(state({ without: check.channels }))).toBeNull();
  });
});
