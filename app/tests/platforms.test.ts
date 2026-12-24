import { describe, expect, it } from "vitest";
import type { ScaleRow } from "../src/engine/types";
import { kineticsArguments, pickKineticsParameter, type KineticsState } from "../src/state/kinetics";
import { pickDyeParameter, proliferationArguments, type ProliferationState } from "../src/state/proliferation";

const row = (index: number, name: string, label?: string): ScaleRow =>
  ({ index, name, label, scale: { type: "linear" }, stored: false }) as unknown as ScaleRow;

const shown = { open: true, sample: 4, sampleName: "A01", population: 9, populationName: "Live", parameters: [], result: null, analysis: {}, loading: false, problem: null };

describe("parameter picks", () => {
  it("finds a proliferation dye by name or label, area first", () => {
    expect(pickDyeParameter([row(0, "FSC-A"), row(1, "CFSE-H"), row(2, "CFSE-A")])).toBe(2);
    expect(pickDyeParameter([row(0, "FSC-A"), row(1, "V450-A", "CellTrace Violet")])).toBe(1);
    expect(pickDyeParameter([row(0, "FSC-A"), row(1, "Time"), row(2, "PE-A")])).toBe(2);
  });

  it("finds a calcium dye for kinetics", () => {
    expect(pickKineticsParameter([row(0, "Time"), row(1, "PE-A"), row(2, "B530-A", "Fluo-4")])).toBe(2);
    expect(pickKineticsParameter([row(0, "Time"), row(1, "Indo-1 Violet-A")])).toBe(1);
  });
});

describe("proliferationArguments", () => {
  const state = (settings: Partial<ProliferationState["settings"]>): ProliferationState => ({
    ...shown,
    settings: { parameter: 2, generation0: null, ratio: null, cv: null, peaks: null, bins: 256, ...settings },
  });

  it("sends only the fixed values", () => {
    expect(proliferationArguments(state({}))).toEqual({ sample: 4, population: 9, parameter: 2, bins: 256 });
    expect(proliferationArguments(state({ ratio: 0.5, cv: 20, peaks: 6, generation0: 5000 }))).toMatchObject({
      ratio: 0.5,
      cv: 20,
      peaks: 6,
      generation0: 5000,
    });
  });

  it("has nothing to send without a parameter", () => {
    expect(proliferationArguments(state({ parameter: null }))).toBeNull();
  });
});

describe("kineticsArguments", () => {
  const state = (settings: Partial<KineticsState["settings"]>): KineticsState => ({
    ...shown,
    settings: {
      parameter: 1,
      statistic: "median",
      percentile: 50,
      thresholdPercentile: 95,
      overThresholdOnly: false,
      smoothing: "none",
      halfWidth: 2,
      bins: 256,
      ranges: [],
      ...settings,
    },
  });

  it("sends the statistic, smoothing and ranges", () => {
    const args = kineticsArguments(state({ statistic: "percentile", percentile: 90, ranges: [[0, 10]] }));
    expect(args).toMatchObject({ statistic: "percentile", percentile: 90, ranges: [[0, 10]], smoothing: "none" });
    expect(args).not.toHaveProperty("threshold_percentile");
  });

  it("takes the threshold from the first range", () => {
    const args = kineticsArguments(state({ statistic: "percent_over_threshold", ranges: [[0, 30], [40, 90]] }));
    expect(args).toMatchObject({ statistic: "percent_over_threshold", threshold_percentile: 95, threshold_range: [0, 30] });
  });

  it("shows the median until a baseline is marked", () => {
    const args = kineticsArguments(state({ statistic: "percent_over_threshold" }));
    expect(args).toMatchObject({ statistic: "median", over_threshold_only: false });
    expect(args).not.toHaveProperty("threshold_percentile");
    expect(kineticsArguments(state({ overThresholdOnly: true }))).toMatchObject({ over_threshold_only: false });
  });
});
