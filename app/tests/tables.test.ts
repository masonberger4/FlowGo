import { describe, expect, it } from "vitest";
import type { PopulationRow } from "../src/engine/types";
import { populationPaths, tableStat } from "../src/state/tables";

function row(id: number, name: string, parent: number | null): PopulationRow {
  return { id, name, parent, kind: "gate", gate: null, inverted: false, parameters: [], count: null } as unknown as PopulationRow;
}

describe("table editor", () => {
  it("names each population by its path from the top of the tree", () => {
    const rows = [row(1, "Cells", null), row(2, "Single", 1), row(3, "Live", 2), row(4, "Beads", null)];
    expect(populationPaths(rows)).toEqual([["Cells"], ["Cells", "Single"], ["Cells", "Single", "Live"], ["Beads"]]);
  });

  it("knows which statistics need a parameter", () => {
    expect(tableStat("count").parameter).toBe(false);
    expect(tableStat("median").parameter).toBe(true);
    expect(tableStat("nonsense").stat).toBe("count");
  });
});
