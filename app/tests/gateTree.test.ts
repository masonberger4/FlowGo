import { describe, expect, it } from "vitest";
import type { PopulationRow, SampleRow } from "../src/engine/types";
import {
  applyTargets,
  descendants,
  formatCount,
  formatPercent,
  kindLabel,
  pathKey,
  pathLabel,
  plural,
  treeLines,
} from "../src/ui/gateTree";

function population(id: number, name: string, parent: number | null, count: number | null = 100): PopulationRow {
  return {
    id,
    name,
    parent,
    kind: "polygon",
    gate: null,
    inverted: false,
    parameters: ["FSC-A", "SSC-A"],
    count,
    of_parent: count === null ? null : 50,
    of_total: count === null ? null : 25,
  };
}

// Cells > Singlets > (CD3+, CD3-), and Debris beside Cells. The engine lists parents before children.
const tree = [
  population(1, "Cells", null),
  population(2, "Debris", null),
  population(3, "Singlets", 1),
  population(4, "CD3+", 3),
  population(5, "CD3-", 3),
];

const names = (closed: string[] = []) =>
  treeLines(tree, new Set(closed)).map((line) => `${"  ".repeat(line.depth - 1)}${line.population.name}`);

describe("treeLines", () => {
  it("lists each population above what is gated from it", () => {
    expect(names()).toEqual(["Cells", "  Singlets", "    CD3+", "    CD3-", "Debris"]);
  });

  it("keeps siblings in the order they were made", () => {
    const lines = treeLines([population(9, "Z", null), population(4, "A", null)], new Set());
    expect(lines.map((line) => line.population.name)).toEqual(["Z", "A"]);
  });

  it("hides what is under a closed population", () => {
    expect(names([pathKey(["Cells", "Singlets"])])).toEqual(["Cells", "  Singlets", "Debris"]);
    expect(names([pathKey(["Cells"])])).toEqual(["Cells", "Debris"]);
  });

  it("says how many children a line has and whether they show", () => {
    const lines = treeLines(tree, new Set([pathKey(["Cells", "Singlets"])]));
    const line = (name: string) => lines.find((row) => row.population.name === name);
    expect(line("Cells")).toMatchObject({ children: 1, open: true, depth: 1 });
    expect(line("Singlets")).toMatchObject({ children: 2, open: false, depth: 2, key: pathKey(["Cells", "Singlets"]) });
    expect(line("Debris")).toMatchObject({ children: 0, open: false });
  });

  it("keeps a closed branch by name, not by id", () => {
    // Another sample has the same tree under other ids.
    const other = tree.map((row) => ({ ...row, id: row.id + 100, parent: row.parent === null ? null : row.parent + 100 }));
    const lines = treeLines(other, new Set([pathKey(["Cells"])]));
    expect(lines.map((line) => line.population.name)).toEqual(["Cells", "Debris"]);
  });

  it("does not hang on a tree that loops", () => {
    const loop = [population(1, "A", 2), population(2, "B", 1), population(3, "C", null)];
    expect(treeLines(loop, new Set()).map((line) => line.population.name)).toEqual(["C"]);
  });

  it("is empty for a sample without gates", () => {
    expect(treeLines([], new Set())).toEqual([]);
  });
});

describe("descendants", () => {
  it("finds everything gated from a population at any depth", () => {
    expect(descendants(tree, 1).sort()).toEqual([3, 4, 5]);
    expect(descendants(tree, 3).sort()).toEqual([4, 5]);
    expect(descendants(tree, 2)).toEqual([]);
  });

  it("does not need parents to come first", () => {
    expect(descendants([...tree].reverse(), 1).sort()).toEqual([3, 4, 5]);
  });
});

describe("pathLabel", () => {
  it("names a population from the top of the tree", () => {
    expect(pathLabel(tree, 4)).toBe("Cells / Singlets / CD3+");
    expect(pathLabel(tree, null)).toBe("All events");
    expect(pathLabel(tree, 77)).toBe("All events");
  });
});

describe("formatting", () => {
  it("groups the thousands of a count", () => {
    expect(formatCount(1234567)).toBe("1,234,567");
    expect(formatCount(0)).toBe("0");
    expect(formatCount(null)).toBe("–");
  });

  it("shows a frequency in three significant digits and at most two decimals", () => {
    expect(formatPercent(100)).toBe("100");
    expect(formatPercent(99.96)).toBe("100");
    expect(formatPercent(99.94)).toBe("99.9");
    expect(formatPercent(48.657747)).toBe("48.7");
    expect(formatPercent(9.994)).toBe("9.99");
    expect(formatPercent(9.996)).toBe("10.0");
    expect(formatPercent(3.0749)).toBe("3.07");
    expect(formatPercent(0.1726)).toBe("0.17");
    expect(formatPercent(0)).toBe("0");
  });

  it("does not show a small share as nothing", () => {
    expect(formatPercent(0.004)).toBe("<0.01");
    expect(formatPercent(0.005)).toBe("0.01");
  });

  it("shows a dash where there is no value", () => {
    expect(formatPercent(null)).toBe("–");
    expect(formatPercent(undefined)).toBe("–");
    expect(formatPercent(Number.NaN)).toBe("–");
  });

  it("names what a population is made by", () => {
    expect(kindLabel("polygon", false)).toBe("Polygon gate");
    expect(kindLabel("range", true)).toBe("Range gate, inverted");
  });

  it("counts in words", () => {
    expect(plural(1, "sample", "samples")).toBe("1 sample");
    expect(plural(1200, "sample", "samples")).toBe("1,200 samples");
  });
});

function sample(id: number, plate: string | null, panel: string): SampleRow {
  return {
    id,
    name: `${id}.fcs`,
    path: `C:\\data\\${id}.fcs`,
    events: 1000,
    bytes: 0,
    well: null,
    plate,
    cytometer: null,
    date: null,
    panel,
    parameters: 8,
    missing: false,
  };
}

describe("applyTargets", () => {
  const samples = [
    sample(1, "Plate 1", "a"),
    sample(2, "Plate 1", "a"),
    sample(3, "Plate 1", "b"),
    sample(4, "Plate 2", "a"),
    sample(5, null, "b"),
  ];

  it("offers every other sample first, never the source itself", () => {
    const [all] = applyTargets(samples, new Set(), 1);
    expect(all).toEqual({ key: "all", label: "All other samples", ids: [2, 3, 4, 5] });
  });

  it("offers the selection, the plate and the panel when they are a part of the rest", () => {
    const targets = applyTargets(samples, new Set([1, 2, 5]), 1);
    expect(targets.map((target) => [target.key, target.ids])).toEqual([
      ["all", [2, 3, 4, 5]],
      ["selected", [2, 5]],
      ["plate", [2, 3]],
      ["panel", [2, 4]],
    ]);
    expect(targets[2]?.label).toBe("The rest of its plate (Plate 1)");
  });

  it("leaves out a group that is empty or that is everything", () => {
    // One plate, one panel, and only the source selected.
    const plate = [sample(1, "P", "a"), sample(2, "P", "a"), sample(3, "P", "a")];
    expect(applyTargets(plate, new Set([1]), 1).map((target) => target.key)).toEqual(["all"]);
    // Everything selected is the same as all.
    expect(applyTargets(plate, new Set([1, 2, 3]), 1).map((target) => target.key)).toEqual(["all"]);
  });

  it("does not offer a plate for a sample that is on none", () => {
    expect(applyTargets(samples, new Set(), 5).map((target) => target.key)).toEqual(["all", "panel"]);
  });

  it("offers nothing without a source or without other samples", () => {
    expect(applyTargets(samples, new Set(), null)).toEqual([]);
    expect(applyTargets(samples, new Set(), 99)).toEqual([]);
    expect(applyTargets([sample(1, null, "a")], new Set([1]), 1)).toEqual([]);
  });
});
