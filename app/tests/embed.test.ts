import { describe, expect, it } from "vitest";
import type { ScaleRow } from "../src/engine/types";
import { DEFAULTS, pickInputs, progressShare, runArguments, type EmbedState } from "../src/state/embed";

const row = (index: number, name: string): ScaleRow =>
  ({ index, name, scale: { type: "linear" }, stored: false }) as unknown as ScaleRow;

const state = (patch: Partial<EmbedState>): EmbedState => ({
  ...DEFAULTS,
  open: true,
  sample: 4,
  sampleName: "A01",
  population: 9,
  populationName: "Lymphocytes",
  parameters: [],
  chosen: [3, 1],
  runs: [],
  running: false,
  status: null,
  done: null,
  problem: null,
  ...patch,
});

describe("pickInputs", () => {
  it("leaves out scatter, time and earlier results", () => {
    const rows = [row(0, "FSC-A"), row(1, "SSC-A"), row(2, "CD3-A"), row(3, "Time"), row(4, "TSNE_X"), row(5, "CD4-A")];
    expect(pickInputs(rows)).toEqual([2, 5]);
  });

  it("takes compensated parameters over their detectors", () => {
    const rows = [row(0, "B5-A"), row(1, "V1-A"), row(2, "Comp-B5-A"), row(3, "Comp-V1-A")];
    expect(pickInputs(rows)).toEqual([2, 3]);
  });

  it("takes everything when nothing else is left", () => {
    expect(pickInputs([row(0, "FSC-A"), row(1, "SSC-A")])).toEqual([0, 1]);
  });
});

describe("runArguments", () => {
  it("sends each tool's own settings, parameters in order", () => {
    expect(runArguments(state({}))).toEqual({
      sample: 4,
      population: 9,
      parameters: [1, 3],
      method: "tsne",
      seed: 1,
      iterations: 1000,
      perplexity: 30,
      opt_sne: true,
    });
    expect(runArguments(state({ method: "flowsom", events: 500 }))).toEqual({
      sample: 4,
      population: 9,
      parameters: [1, 3],
      method: "flowsom",
      seed: 1,
      events: 500,
      xdim: 10,
      ydim: 10,
      metaclusters: 10,
    });
    expect(runArguments(state({ method: "umap" }))).toMatchObject({ neighbors: 15, min_dist: 0.5 });
  });

  it("needs a parameter", () => {
    expect(runArguments(state({ chosen: [] }))).toBeNull();
  });
});

describe("progressShare", () => {
  it("is unknown without a step count", () => {
    expect(progressShare(null)).toBeNull();
    expect(progressShare({ running: true, method: "t-SNE", phase: "Reading", step: 0, of: 0 })).toBeNull();
    expect(progressShare({ running: true, method: "t-SNE", phase: "Mapping", step: 250, of: 1000 })).toBe(0.25);
  });
});
