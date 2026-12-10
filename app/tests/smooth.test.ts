import { describe, expect, it } from "vitest";
import { blurGrid, blurRow, contourSegments, countTicks, gaussianKernel, halveGrid, probabilityLevels } from "../src/plot/smooth";

const sum = (values: ArrayLike<number>) => Array.from(values).reduce((total, value) => total + value, 0);

describe("smoothing", () => {
  it("has a kernel that sums to one and is widest in the middle", () => {
    const kernel = gaussianKernel(1.5);
    expect(kernel.length).toBe(11);
    expect(sum(kernel)).toBeCloseTo(1, 5);
    expect(kernel[5]).toBeGreaterThan(kernel[4] as number);
    expect(kernel[0]).toBeCloseTo(kernel[10] as number, 7);
  });

  it("spreads a count without losing any away from the edges", () => {
    const grid = new Uint32Array(31 * 31);
    grid[15 * 31 + 15] = 100;
    const blurred = blurGrid(grid, 31, 31, 2);
    expect(sum(blurred)).toBeCloseTo(100, 3);
    expect(blurred[15 * 31 + 15]).toBeLessThan(100);
    // The same in every direction.
    expect(blurred[15 * 31 + 12]).toBeCloseTo(blurred[12 * 31 + 15] as number, 5);
    expect(blurred[15 * 31 + 18]).toBeCloseTo(blurred[15 * 31 + 12] as number, 5);
  });

  it("drops what spreads past the edge and leaves an empty grid empty", () => {
    const grid = new Uint32Array(8 * 8);
    grid[0] = 10;
    expect(sum(blurGrid(grid, 8, 8, 1))).toBeLessThan(10);
    expect(sum(blurGrid(new Uint32Array(64), 8, 8, 1))).toBe(0);
  });

  it("smooths a row of bins and keeps a pile at its end standing", () => {
    const bins = new Uint32Array(21);
    bins[10] = 9;
    const row = blurRow(bins, 1);
    expect(row.length).toBe(21);
    expect(row[10]).toBeGreaterThan(row[9] as number);
    expect(row[9]).toBeCloseTo(row[11] as number, 6);
    expect(sum(row)).toBeCloseTo(9, 4);
    // A level row stays level, right up to both ends.
    const level = blurRow(new Uint32Array(12).fill(4), 2);
    expect(Math.min(...level)).toBeCloseTo(4, 5);
    expect(Math.max(...level)).toBeCloseTo(4, 5);
  });

  it("halves a grid by adding cells four at a time", () => {
    const grid = Uint32Array.from([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    expect(Array.from(halveGrid(grid, 4, 4))).toEqual([14, 22, 46, 54]);
  });
});

describe("contours", () => {
  /** A hill on a grid: round in the middle, or longer than wide and off to one side. */
  function hill(size: number, round = true): Float32Array {
    const grid = new Float32Array(size * size);
    const [cx, cy, sx, sy] = round ? [(size - 1) / 2, (size - 1) / 2, 6, 6] : [size * 0.41, size * 0.57, 5.3, 8.1];
    for (let row = 0; row < size; row++) {
      for (let column = 0; column < size; column++) {
        grid[row * size + column] = Math.exp(-((column - cx) ** 2 / (2 * sx * sx) + (row - cy) ** 2 / (2 * sy * sy)));
      }
    }
    return grid;
  }

  it("puts levels where they leave out equal steps of the events", () => {
    const grid = hill(96, false);
    const total = sum(grid);
    const levels = probabilityLevels(grid, 0.1);
    expect(levels).toHaveLength(9);
    expect([...levels].sort((a, b) => a - b)).toEqual(levels);
    levels.forEach((level, index) => {
      const inside = sum(grid.filter((value) => value >= level));
      expect(inside / total).toBeGreaterThan(0.9 - index * 0.1 - 0.02);
      expect(inside / total).toBeLessThan(0.9 - index * 0.1 + 0.02);
    });
    expect(probabilityLevels(new Float32Array(16), 0.1)).toEqual([]);
  });

  it("traces a closed ring around a hill at the level's distance", () => {
    const size = 64;
    const grid = hill(size);
    const level = Math.exp(-(10 * 10) / (2 * 6 * 6)); // the hill's height 10 cells out
    const [pieces] = contourSegments(grid, size, size, [level]);
    if (pieces === undefined) throw new Error("no contour");
    expect(pieces.length).toBeGreaterThan(40 * 4);
    const ends = new Map<string, number>();
    for (let i = 0; i < pieces.length; i += 2) {
      const x = pieces[i] as number;
      const y = pieces[i + 1] as number;
      // A cell's centre is at its index plus one half.
      expect(Math.hypot(x - size / 2, y - size / 2)).toBeCloseTo(10, 0);
      const key = `${x.toFixed(4)},${y.toFixed(4)}`;
      ends.set(key, (ends.get(key) ?? 0) + 1);
    }
    // Every end of a piece is shared with exactly one other piece: the line closes.
    expect([...ends.values()].every((count) => count === 2)).toBe(true);
  });

  it("closes a line at the edge of the grid", () => {
    const grid = new Float32Array(16).fill(1);
    const [pieces] = contourSegments(grid, 4, 4, [0.5]);
    const ends = new Map<string, number>();
    for (let i = 0; i < (pieces?.length ?? 0); i += 2) {
      const key = `${pieces?.[i]},${pieces?.[i + 1]}`;
      ends.set(key, (ends.get(key) ?? 0) + 1);
    }
    expect(ends.size).toBeGreaterThan(0);
    expect([...ends.values()].every((count) => count === 2)).toBe(true);
  });
});

describe("count ticks", () => {
  it("steps in round numbers from zero", () => {
    expect(countTicks(8300)).toEqual([0, 2000, 4000, 6000, 8000]);
    expect(countTicks(47)).toEqual([0, 10, 20, 30, 40]);
    expect(countTicks(1)).toEqual([0, 0.2, 0.4, 0.6, 0.8, 1]);
    expect(countTicks(0)).toEqual([0]);
  });
});
