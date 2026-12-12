import { describe, expect, it } from "vitest";
import { orderFiles, orderStandardsByMfi, replicateLayout } from "../src/state/legendplex";

describe("LEGENDplex sample setup", () => {
  it("lays out replicates AABBCC and ABCABC", () => {
    const wells = ["C1", "C2", "C3", "C4", "C5", "C6"];
    expect(replicateLayout(wells, 2, "AABBCC", "Sample", 1).map((s) => s.sample)).toEqual([
      "Sample1", "Sample1", "Sample2", "Sample2", "Sample3", "Sample3",
    ]);
    expect(replicateLayout(wells, 2, "ABCABC", "S", 2).map((s) => s.sample)).toEqual([
      "S1", "S2", "S3", "S1", "S2", "S3",
    ]);
  });

  it("orders files by time, then by well", () => {
    const f = (well: string, acquired: string | null) => ({ sample: 0, name: well, well, acquired });
    const files = [f("A2", "2026-01-01T10:00:00"), f("B1", null), f("A1", "2026-01-01T09:00:00"), f("A3", null)];
    expect(orderFiles(files, "time").map((x) => x.well)).toEqual(["A1", "A2", "B1", "A3"]);
    expect(orderFiles(files, "row").map((x) => x.well)).toEqual(["A1", "A2", "A3", "B1"]);
    expect(orderFiles(files, "column").map((x) => x.well)).toEqual(["A1", "B1", "A2", "A3"]);
  });

  it("gives the brightest standards the top level", () => {
    const standards = [
      { well: "A1", level: 7 },
      { well: "B1", level: 7 },
      { well: "C1", level: 0 },
    ];
    const m = { A1: { X: { mfi: 10, count: 300 } }, B1: { X: { mfi: 5000, count: 300 } }, C1: { X: { mfi: 9000, count: 300 } } };
    expect(orderStandardsByMfi(standards, m)).toEqual([
      { well: "C1", level: 7 },
      { well: "B1", level: 7 },
      { well: "A1", level: 0 },
    ]);
  });
});
