import { describe, expect, it } from "vitest";
import { rgbToOklab, type ThemeName } from "../src/plot/colormap";
import { heatColour } from "../src/ui/heatmap/plate";
import { DEFAULT_SCHEME, HEAT_SCHEMES, heatRamp, heatScheme, readHeatColours } from "../src/ui/heatmap/schemes";

const THEMES: ThemeName[] = ["light", "dark"];

/** A ramp's colour at one of its 256 places, in OKLab. */
function lab(ramp: Uint8ClampedArray, index: number): [number, number, number] {
  return rgbToOklab([ramp[index * 4] as number, ramp[index * 4 + 1] as number, ramp[index * 4 + 2] as number]);
}

const chroma = ([, a, b]: [number, number, number]): number => Math.hypot(a, b);

describe("heat map colour schemes", () => {
  it("names each scheme once and starts with the plots' own", () => {
    const keys = HEAT_SCHEMES.map((scheme) => scheme.key);
    expect(new Set(keys).size).toBe(keys.length);
    expect(new Set(HEAT_SCHEMES.map((scheme) => scheme.label)).size).toBe(keys.length);
    expect(DEFAULT_SCHEME).toBe("teal");
    expect(heatScheme("no such scheme").key).toBe("teal");
  });

  it("runs every sequential scheme one way in lightness, in both themes", () => {
    for (const scheme of HEAT_SCHEMES.filter((row) => row.kind === "sequential")) {
      for (const theme of THEMES) {
        const ramp = heatRamp(scheme.key, theme, false);
        const first = lab(ramp, 0)[0];
        const last = lab(ramp, 255)[0];
        const rising = last > first;
        // The ends are far enough apart to tell a full well from an empty one.
        expect(Math.abs(last - first), `${scheme.key} ${theme}`).toBeGreaterThan(0.4);
        for (let i = 8; i < 256; i += 8) {
          const step = lab(ramp, i)[0] - lab(ramp, i - 8)[0];
          expect(rising ? step : -step, `${scheme.key} ${theme} at ${i}`).toBeGreaterThan(0);
        }
      }
    }
  });

  it("gives a diverging scheme two hues around a neutral middle", () => {
    for (const scheme of HEAT_SCHEMES.filter((row) => row.kind === "diverging")) {
      for (const theme of THEMES) {
        const ramp = heatRamp(scheme.key, theme, false);
        const low = lab(ramp, 0);
        const middle = lab(ramp, 128);
        const high = lab(ramp, 255);
        expect(chroma(middle), `${scheme.key} ${theme}`).toBeLessThan(0.02);
        expect(chroma(low)).toBeGreaterThan(0.08);
        expect(chroma(high)).toBeGreaterThan(0.08);
        // The ends point to opposite sides of the colour wheel.
        expect(low[1] * high[1] + low[2] * high[2]).toBeLessThan(0);
        // And they stand equally far from the middle in lightness.
        expect(Math.abs(Math.abs(low[0] - middle[0]) - Math.abs(high[0] - middle[0]))).toBeLessThan(0.08);
      }
    }
  });

  it("turns a scheme round when reversed", () => {
    for (const scheme of HEAT_SCHEMES) {
      const ramp = heatRamp(scheme.key, "light", false);
      const reversed = heatRamp(scheme.key, "light", true);
      expect(heatColour(reversed, 0).fill).toBe(heatColour(ramp, 1).fill);
      expect(heatColour(reversed, 1).fill).toBe(heatColour(ramp, 0).fill);
    }
  });

  it("reads a stored choice and forgives a bad one", () => {
    expect(readHeatColours(null)).toEqual({ scheme: "teal", reversed: false });
    expect(readHeatColours('{"scheme":"viridis","reversed":true}')).toEqual({ scheme: "viridis", reversed: true });
    expect(readHeatColours('{"scheme":"gone","reversed":"yes"}')).toEqual({ scheme: "teal", reversed: false });
    expect(readHeatColours("not json")).toEqual({ scheme: "teal", reversed: false });
    expect(readHeatColours("null")).toEqual({ scheme: "teal", reversed: false });
  });
});
