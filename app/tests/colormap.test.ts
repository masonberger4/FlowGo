import { describe, expect, it } from "vitest";
import { buildRamp, RAMP_STOPS, rampIndex, rgbToOklab } from "../src/plot/colormap";

function lightness(ramp: Uint8ClampedArray, index: number): number {
  const [l] = rgbToOklab([ramp[index * 4] as number, ramp[index * 4 + 1] as number, ramp[index * 4 + 2] as number]);
  return l;
}

describe("the density ramp", () => {
  it("gets steadily darker on the light theme and lighter on the dark one", () => {
    for (const [theme, direction] of [["light", -1], ["dark", 1]] as const) {
      const ramp = buildRamp(RAMP_STOPS[theme]);
      expect(ramp.length).toBe(1024);
      for (let i = 8; i < 256; i += 8) {
        const step = (lightness(ramp, i) - lightness(ramp, i - 8)) * direction;
        expect(step, `${theme} ramp at ${i}`).toBeGreaterThan(0);
      }
      // Far enough apart from end to end to read as a scale.
      expect(Math.abs(lightness(ramp, 255) - lightness(ramp, 0))).toBeGreaterThan(0.45);
    }
  });

  it("starts and ends on its stops, fully opaque", () => {
    const ramp = buildRamp(RAMP_STOPS.light);
    expect([...ramp.slice(0, 4)]).toEqual([0xcf, 0xe8, 0xec, 255]);
    expect([...ramp.slice(1020)]).toEqual([0x0b, 0x3f, 0x55, 255]);
  });
});

describe("where a count falls on the ramp", () => {
  it("puts the densest bin at the end and keeps a single event visible", () => {
    expect(rampIndex(0, 500)).toBe(0);
    expect(rampIndex(500, 500)).toBe(255);
    expect(rampIndex(1, 500)).toBeGreaterThan(30);
    expect(rampIndex(1, 1)).toBe(255);
  });

  it("never goes down as the count goes up, and never leaves the ramp", () => {
    let before = 0;
    for (const count of [1, 2, 5, 20, 100, 1000, 50000, 60000]) {
      const index = rampIndex(count, 50000);
      expect(index).toBeGreaterThanOrEqual(before);
      expect(index).toBeLessThanOrEqual(255);
      before = index;
    }
  });
});
