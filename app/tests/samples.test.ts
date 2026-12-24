import { describe, expect, it } from "vitest";
import type { PanelParameter, SampleRow } from "../src/engine/types";
import { defaultAxes } from "../src/plot/axes";
import { filterSamples, labelLine, labelLines, sortSamples, visibleRange, wellOrder } from "../src/ui/samples";

function sample(id: number, name: string, well: string | null, events: number, plate: string | null = null): SampleRow {
  return {
    id,
    name,
    path: `C:\\data\\${name}`,
    events,
    bytes: 0,
    well,
    plate,
    cytometer: null,
    date: null,
    panel: "p",
    parameters: 3,
    missing: false,
  };
}

const samples = [
  sample(1, "B1 beads.fcs", "B1", 500),
  sample(2, "A10 cells.fcs", "A10", 9000),
  sample(3, "A2 cells.fcs", "A02", 9000),
  sample(4, "tube 7.fcs", null, 120),
  sample(5, "H12 cells.fcs", "H12", 30, "Plate_002"),
];

const ids = (rows: readonly SampleRow[]) => rows.map((row) => row.id);

describe("wells", () => {
  it("reads padded and unpadded wells alike", () => {
    expect(wellOrder("A2")).toEqual([1, 2]);
    expect(wellOrder("A02")).toEqual([1, 2]);
    expect(wellOrder(" h12 ")).toEqual([8, 12]);
    expect(wellOrder("AA3")).toEqual([27, 3]);
    expect(wellOrder(null)).toBeNull();
    expect(wellOrder("Tube 1")).toBeNull();
  });
});

describe("sorting the sample list", () => {
  it("orders wells by row then column, with samples that have no well last", () => {
    expect(ids(sortSamples(samples, { key: "well", descending: false }))).toEqual([3, 2, 1, 5, 4]);
  });

  it("orders names the way a person reads numbers", () => {
    expect(ids(sortSamples(samples, { key: "name", descending: false }))).toEqual([3, 2, 1, 5, 4]);
  });

  it("keeps the order samples were added in for ties, in both directions", () => {
    expect(ids(sortSamples(samples, { key: "events", descending: true }))).toEqual([2, 3, 1, 4, 5]);
    expect(ids(sortSamples(samples, { key: "events", descending: false }))).toEqual([5, 4, 1, 2, 3]);
    expect(ids(sortSamples(samples, { key: "added", descending: false }))).toEqual([1, 2, 3, 4, 5]);
  });

  it("does not change the list it is given", () => {
    sortSamples(samples, { key: "name", descending: true });
    expect(ids(samples)).toEqual([1, 2, 3, 4, 5]);
  });
});

describe("filtering the sample list", () => {
  it("matches every word against name, well and plate", () => {
    expect(ids(filterSamples(samples, "cells"))).toEqual([2, 3, 5]);
    expect(ids(filterSamples(samples, "CELLS a10"))).toEqual([2]);
    expect(ids(filterSamples(samples, "plate_002"))).toEqual([5]);
    expect(ids(filterSamples(samples, "  "))).toEqual([1, 2, 3, 4, 5]);
    expect(ids(filterSamples(samples, "nothing"))).toEqual([]);
  });
});

describe("the rows that exist for a long list", () => {
  it("covers what is on screen plus a margin, and stays inside the list", () => {
    expect(visibleRange(0, 300, 30, 5000)).toEqual({ first: 0, last: 18 });
    expect(visibleRange(3000, 300, 30, 5000)).toEqual({ first: 92, last: 118 });
    expect(visibleRange(149_900, 300, 30, 5000)).toEqual({ first: 4988, last: 5000 });
    expect(visibleRange(0, 300, 30, 4)).toEqual({ first: 0, last: 4 });
    expect(visibleRange(900, 300, 30, 0)).toEqual({ first: 22, last: 22 });
  });
});

describe("what a plate map says", () => {
  const plain = { name: "a.fcs", well: "A1", plate: null } as SampleRow;
  const held = { ...plain, labels: { "Cell line": "HeLa", Stain: "PE" } };

  it("is written on one line or on several", () => {
    expect(labelLine(plain)).toBe("");
    expect(labelLine(held)).toBe("HeLa · PE");
    expect(labelLines(held)).toEqual(["Cell line: HeLa", "Stain: PE"]);
  });

  it("is found by the filter", () => {
    expect(filterSamples([plain, held], "hela a1")).toEqual([held]);
  });
});

describe("the axes a sample is first shown on", () => {
  const named = (...names: string[]): PanelParameter[] => names.map((name) => ({ name, range: 1 }));

  it("prefers forward against side scatter, by area", () => {
    expect(defaultAxes(named("Time", "FSC-H", "FSC-A", "SSC (Violet)-H", "SSC (Violet)-A", "B5-A"))).toEqual([2, 4]);
    expect(defaultAxes(named("FSC", "SSC", "FL1"))).toEqual([0, 1]);
  });

  it("falls back to the first two parameters", () => {
    expect(defaultAxes(named("FL1-A", "FL2-A", "FL3-A"))).toEqual([0, 1]);
    expect(defaultAxes(named("FL1-A", "FSC-A"))).toEqual([1, 0]);
    expect(defaultAxes(named("Only"))).toEqual([0, 0]);
  });
});
