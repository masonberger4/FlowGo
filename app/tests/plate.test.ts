import { describe, expect, it } from "vitest";
import type { PopulationRow, SampleRow } from "../src/engine/types";
import { buildRamp, RAMP_STOPS } from "../src/plot/colormap";
import {
  formatHeat,
  formatShort,
  heatColour,
  heatPosition,
  heatStat,
  plateGrid,
  plateSources,
  plateText,
  populationPaths,
  type HeatCell,
} from "../src/ui/heatmap/plate";

const sample = (id: number, plate: string | null): SampleRow => ({ id, plate }) as SampleRow;
const population = (id: number, name: string, parent: number | null): PopulationRow => ({ id, name, parent }) as PopulationRow;
const cell = (sample: number, row: number | undefined, column: number | undefined, value: number | null): HeatCell => ({
  sample,
  name: `S${sample}`,
  ...(row === undefined ? {} : { row, column }),
  value,
});

describe("plateSources", () => {
  it("offers all samples, each plate when there are several, and each group", () => {
    const samples = [sample(1, "P1"), sample(2, "P2"), sample(3, "P1"), sample(4, null)];
    const sources = plateSources(samples, [{ id: 7, name: "Treated", members: [2, 3] }]);
    expect(sources.map((row) => row.key)).toEqual(["all", "plate:P1", "plate:P2", "group:7"]);
    expect(sources[0]?.samples).toEqual([1, 2, 3, 4]);
    expect(sources[1]?.samples).toEqual([1, 3]);
    expect(sources[3]).toEqual({ key: "group:7", label: "Group Treated", samples: [2, 3] });
  });

  it("does not list a single plate apart from all samples", () => {
    expect(plateSources([sample(1, "P1"), sample(2, "P1")], []).map((row) => row.key)).toEqual(["all"]);
  });
});

describe("populationPaths", () => {
  it("names each population by its path, children after their parent", () => {
    const paths = populationPaths([population(1, "Cells", null), population(2, "Other", null), population(3, "Live", 1), population(4, "CD4", 3)]);
    expect(paths.map((choice) => choice.label)).toEqual(["Cells", "Cells / Live", "Cells / Live / CD4", "Other"]);
    expect(paths[2]?.path).toEqual(["Cells", "Live", "CD4"]);
  });
});

describe("plateGrid", () => {
  it("lays samples on 96 wells and keeps the first of a doubled well", () => {
    const grid = plateGrid([cell(1, 0, 0, 5), cell(2, 7, 11, 9), cell(3, 0, 0, 1), cell(4, undefined, undefined, 2)]);
    expect([grid.rows, grid.columns]).toEqual([8, 12]);
    expect(grid.wells[0]?.[0]?.cell?.sample).toBe(1);
    expect(grid.wells[0]?.[0]?.hidden.map((hidden) => hidden.sample)).toEqual([3]);
    expect(grid.wells[7]?.[11]?.label).toBe("H12");
    expect(grid.wells[7]?.[11]?.cell?.sample).toBe(2);
    expect(grid.doubled).toBe(1);
    expect(grid.unplaced.map((left) => left.sample)).toEqual([4]);
  });

  it("grows to 384 wells when a sample sits outside 96", () => {
    const grid = plateGrid([cell(1, 8, 0, 5)]);
    expect([grid.rows, grid.columns]).toEqual([16, 24]);
    expect(grid.wells[8]?.[0]?.label).toBe("I1");
  });

  it("copies as a table with empty wells left empty", () => {
    const lines = plateText(plateGrid([cell(1, 0, 1, 2.5), cell(2, 1, 0, null)])).split("\n");
    expect(lines).toHaveLength(9);
    expect(lines[0]?.split("\t").slice(0, 3)).toEqual(["", "1", "2"]);
    expect(lines[1]?.split("\t").slice(0, 3)).toEqual(["A", "", "2.5"]);
    expect(lines[2]?.split("\t").slice(0, 2)).toEqual(["B", ""]);
  });
});

describe("colours and numbers", () => {
  it("places a value between the plate's ends", () => {
    expect(heatPosition(5, 0, 10)).toBe(0.5);
    expect(heatPosition(-1, 0, 10)).toBe(0);
    expect(heatPosition(11, 0, 10)).toBe(1);
    expect(heatPosition(3, 3, 3)).toBe(0.5);
  });

  it("picks text that reads on each end of both ramps", () => {
    const light = buildRamp(RAMP_STOPS.light);
    expect(heatColour(light, 0).darkText).toBe(true);
    expect(heatColour(light, 1).darkText).toBe(false);
    const dark = buildRamp(RAMP_STOPS.dark);
    expect(heatColour(dark, 0).darkText).toBe(false);
    expect(heatColour(dark, 1).darkText).toBe(true);
    expect(heatColour(light, 0).fill).toMatch(/^rgb\(\d+, \d+, \d+\)$/);
  });

  it("writes values long and short", () => {
    expect(formatHeat(12.345, true)).toBe("12.3%");
    expect(formatHeat(12345.6, false)).toBe("12,346");
    expect(formatHeat(null, false)).toBe("–");
    expect(formatShort(12345.6, false)).toBe("12.3k");
    expect(formatShort(4_560_000, false)).toBe("4.6M");
    expect(formatShort(523.4, false)).toBe("523");
    expect(formatShort(52.35, false)).toBe("52.4");
    expect(formatShort(0.0123, false)).toBe("0.012");
    expect(formatShort(100, true)).toBe("100");
    expect(formatShort(45.67, true)).toBe("45.7");
    expect(formatShort(null, false)).toBe("");
    expect(heatStat("median").parameter).toBe(true);
    expect(heatStat("nonsense").stat).toBe("count");
  });
});
