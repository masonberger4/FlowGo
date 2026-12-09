// The colours of a density plot: one hue, from near the plot's surface for
// a bin with few events to its far end for the densest bin. One hue keeps
// "more" reading as "more" and leaves the other hues free for gates and
// overlays. Each theme has its own ramp, chosen against its own surface.

type Rgb = [number, number, number];
type Lab = [number, number, number];

function hexToRgb(hex: string): Rgb {
  const value = Number.parseInt(hex.slice(1), 16);
  return [(value >> 16) & 255, (value >> 8) & 255, value & 255];
}

function toLinear(channel: number): number {
  const c = channel / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function fromLinear(value: number): number {
  const c = value <= 0.0031308 ? value * 12.92 : 1.055 * value ** (1 / 2.4) - 0.055;
  return Math.round(Math.min(1, Math.max(0, c)) * 255);
}

// OKLab, so that steps along the ramp look even.
export function rgbToOklab([r, g, b]: Rgb): Lab {
  const lr = toLinear(r);
  const lg = toLinear(g);
  const lb = toLinear(b);
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

function oklabToRgb([L, a, b]: Lab): Rgb {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    fromLinear(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
    fromLinear(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
    fromLinear(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
  ];
}

/** The stops of each theme's ramp, from few events to many. */
export const RAMP_STOPS = {
  light: ["#cfe8ec", "#93d0d8", "#4bb0bf", "#1e8799", "#126177", "#0b3f55"],
  dark: ["#1f4955", "#1f6c7c", "#2994a4", "#50bcc7", "#93dde1", "#d8f8f5"],
} as const;

export type ThemeName = keyof typeof RAMP_STOPS;

/** A ramp as 256 colours, four bytes each (red, green, blue, opaque). */
export function buildRamp(stops: readonly string[]): Uint8ClampedArray {
  const labs = stops.map((stop) => rgbToOklab(hexToRgb(stop)));
  const ramp = new Uint8ClampedArray(256 * 4);
  const last = labs.length - 1;
  for (let i = 0; i < 256; i++) {
    const position = (i / 255) * last;
    const index = Math.min(Math.floor(position), last - 1);
    const t = position - index;
    const from = labs[index] as Lab;
    const to = labs[index + 1] as Lab;
    const [r, g, b] = oklabToRgb([
      from[0] + (to[0] - from[0]) * t,
      from[1] + (to[1] - from[1]) * t,
      from[2] + (to[2] - from[2]) * t,
    ]);
    ramp[i * 4] = r;
    ramp[i * 4 + 1] = g;
    ramp[i * 4 + 2] = b;
    ramp[i * 4 + 3] = 255;
  }
  return ramp;
}

/** How far along the ramp a bin with one event starts, so it stays visible. */
const FLOOR = 0.12;

/**
 * Where a bin's count falls on the ramp, from 0 to 255. Counts are
 * compressed by a logarithm, because a few bins hold most of the events,
 * and a bin with a single event still gets a visible colour.
 */
export function rampIndex(count: number, peak: number): number {
  if (count <= 0) return 0;
  const t = peak <= 1 ? 1 : Math.min(1, Math.log1p(count) / Math.log1p(peak));
  return Math.round(255 * (FLOOR + (1 - FLOOR) * t));
}
