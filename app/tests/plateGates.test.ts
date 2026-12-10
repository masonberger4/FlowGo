import { describe, expect, it } from "vitest";
import { rowsProblem, stepsOf, usualRows } from "../src/plot/plateGates";

const list = (names: [string, string?][]) => names.map(([name, label], index) => ({ index, name, label }));

describe("the gates a plate starts with", () => {
  it("finds scatter area, width and a viability dye by name", () => {
    const rows = usualRows(
      list([["Time"], ["FSC-A"], ["FSC-H"], ["FSC-W"], ["SSC (Violet)-A"], ["B1 (530)-A", "CD3"], ["V7 (780)-A", "Live Dead"]]),
    );
    expect(rows.map((row) => [row.kind, row.on, row.x, row.y])).toEqual([
      ["cells", true, 1, 4],
      ["single_cells", true, 1, 3],
      ["live", true, 6, 4],
    ]);
    expect(rowsProblem(rows)).toBeNull();
    expect(stepsOf(rows)).toEqual([
      { kind: "cells", name: "Cells", x: 1, y: 4 },
      { kind: "single_cells", name: "Single Cells", x: 1, y: 3 },
      { kind: "live", name: "Live", x: 6, y: 4 },
    ]);
  });

  it("uses height where there is no width, and reads the other maker's scatter names", () => {
    const rows = usualRows(list([["FS00-A"], ["FS00-H"], ["SS01-A"], ["FL12-A", "GFP"], ["FL21-A"]]));
    expect(rows.map((row) => [row.on, row.x, row.y])).toEqual([
      [true, 0, 2],
      [true, 0, 1],
      // No parameter says it is a viability dye, so the live gate waits to be given one.
      [false, -1, 2],
    ]);
    expect(stepsOf(rows).map((step) => step.kind)).toEqual(["cells", "single_cells"]);
  });

  it("says what is missing before anything is run", () => {
    const rows = usualRows(list([["B530-A"], ["R670-A"]]));
    expect(rows.every((row) => !row.on)).toBe(true);
    expect(rowsProblem(rows)).toBe("Choose at least one gate.");
    const live = rows.map((row) => (row.kind === "live" ? { ...row, on: true } : row));
    expect(rowsProblem(live)).toBe("Choose both parameters for Live.");
    const same = live.map((row) => ({ ...row, x: 0, y: 0 }));
    expect(rowsProblem(same)).toBe("Live needs two different parameters.");
  });
});
