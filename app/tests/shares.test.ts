import { describe, expect, it } from "vitest";
import type { SampleRow } from "../src/engine/types";
import { fitColumns, fitSize } from "../src/plot/steps";
import { farText, type Share } from "../src/state/shares";
import { sortSamples } from "../src/ui/samples";

const plate = (percents: (number | null)[], name = "P1", from = 1) => ({
  samples: percents.map((_, at) => ({ id: from + at, plate: name, panel: "p" }) as SampleRow),
  shares: new Map<number, Share>(percents.map((percent, at) => [from + at, { percent, count: percent }])),
});

it("says how far is far", () => {
  expect(farText({ sample: 1, usual: 80.25, limit: 2 })).toBe("more than 2.00 points from the median of its plate, 80.3%");
});

it("sorts by percent with missing values last both ways", () => {
  const { samples, shares } = plate([50, null, 10, 90]);
  const ids = (descending: boolean) => sortSamples(samples, { key: "percent", descending }, shares).map((row) => row.id);
  expect(ids(false)).toEqual([3, 1, 4, 2]);
  expect(ids(true)).toEqual([4, 1, 3, 2]);
});

describe("plots that fit", () => {
  const space = { width: 620, height: 500 };
  it("shows a whole plate inside the space", () => {
    const size = fitSize(space, 8, 12);
    expect(12 * (size + 2) + 11 * 2).toBeLessThanOrEqual(space.width);
    expect(8 * (size + 2) + 7 * 2).toBeLessThanOrEqual(space.height);
    expect(size).toBeGreaterThan(40);
  });
  it("never shrinks to nothing, and picks the columns that leave the most room", () => {
    expect(fitSize({ width: 0, height: 0 }, 8, 12)).toBe(20);
    expect(fitColumns(space, 6)).toBe(3);
  });
});
