// The colours a plate heat map can wear. One hue is the plots' own ramp;
// the others are for a reader who wants a different hue, a ramp that keeps
// its order in grey print or for colour-blind eyes (Viridis, Magma), or two
// hues around a neutral middle. No drawing here, so unit tests cover it.

import { buildRamp, RAMP_STOPS, type ThemeName } from "../../plot/colormap";

export interface HeatScheme {
  key: string;
  label: string;
  /**
   * `sequential` runs from little to much in one direction of lightness.
   * `diverging` runs from one hue to another through a neutral middle,
   * which stands for the value halfway between the plate's ends.
   */
  kind: "sequential" | "diverging";
  /** The stops in each theme, from the smallest value to the largest. */
  stops: Record<ThemeName, readonly string[]>;
}

// Matplotlib's Viridis and Magma, ten stops each. They run dark to light
// in both themes, as readers know them.
const VIRIDIS = ["#440154", "#482878", "#3e4989", "#31688e", "#26828e", "#1f9e89", "#35b779", "#6ece58", "#b5de2b", "#fde725"] as const;
const MAGMA = ["#000004", "#180f3d", "#440f76", "#721f81", "#9e2f7f", "#cd4071", "#f1605d", "#fd9668", "#feca8d", "#fcfdbf"] as const;

/**
 * The schemes on offer, the default first. A one-hue scheme starts near
 * the theme's surface, so "more" is the colour that stands out, light or
 * dark.
 */
export const HEAT_SCHEMES: readonly HeatScheme[] = [
  { key: "teal", label: "Teal", kind: "sequential", stops: RAMP_STOPS },
  {
    key: "blue",
    label: "Blue",
    kind: "sequential",
    stops: {
      light: ["#dbe9f6", "#a6cbe6", "#6aaad8", "#3683c0", "#15599f", "#0a336b"],
      dark: ["#1d3856", "#1f548c", "#317bbb", "#62a3d8", "#a3cbea", "#e1effa"],
    },
  },
  {
    key: "green",
    label: "Green",
    kind: "sequential",
    stops: {
      light: ["#e0f3db", "#a9dba3", "#72c074", "#39a055", "#12732f", "#04451c"],
      dark: ["#183d25", "#1c6034", "#2f8c4b", "#5db56c", "#a1d99f", "#e0f5dc"],
    },
  },
  {
    key: "red",
    label: "Red",
    kind: "sequential",
    stops: {
      light: ["#fde2d8", "#fbb39b", "#f57b5c", "#dc3b2e", "#aa1519", "#69040f"],
      dark: ["#4a1a1c", "#7d1e20", "#b5332c", "#e2614c", "#f5a690", "#fde5dc"],
    },
  },
  {
    key: "purple",
    label: "Purple",
    kind: "sequential",
    stops: {
      light: ["#ebe8f4", "#c5c2e0", "#9f98cc", "#7a69b5", "#57379a", "#3a0f75"],
      dark: ["#2d2450", "#49378a", "#6e57b6", "#9985d3", "#c5b9ea", "#ebe6fa"],
    },
  },
  {
    key: "grey",
    label: "Gray",
    kind: "sequential",
    stops: {
      light: ["#e4e6e7", "#bcc0c2", "#93989b", "#6a7073", "#42474a", "#1c1f21"],
      dark: ["#3b4043", "#5a6064", "#7f868a", "#a8aeb2", "#cfd4d7", "#f2f4f5"],
    },
  },
  {
    key: "heat",
    label: "Yellow to red",
    kind: "sequential",
    stops: {
      light: ["#fff7b5", "#fedc78", "#fdb24d", "#f9813a", "#e3401f", "#a80a26"],
      dark: ["#5c1019", "#a01f1e", "#d5492a", "#f1893b", "#f9c25d", "#fdf2a8"],
    },
  },
  { key: "viridis", label: "Viridis", kind: "sequential", stops: { light: VIRIDIS, dark: VIRIDIS } },
  { key: "magma", label: "Magma", kind: "sequential", stops: { light: MAGMA, dark: MAGMA } },
  {
    key: "blue-red",
    label: "Blue to red",
    kind: "diverging",
    stops: {
      light: ["#1f5fa8", "#5f9bcf", "#b3d0e6", "#eeeeee", "#f2b9a6", "#d9644f", "#ad1a27"],
      dark: ["#7fbdf0", "#4a8cc9", "#35597f", "#33383b", "#7f4540", "#cf6351", "#f7a08c"],
    },
  },
];

export const DEFAULT_SCHEME = (HEAT_SCHEMES[0] as HeatScheme).key;

/** The scheme of a key, or the default for a key that is not known. */
export function heatScheme(key: string): HeatScheme {
  return HEAT_SCHEMES.find((scheme) => scheme.key === key) ?? (HEAT_SCHEMES[0] as HeatScheme);
}

/** A scheme as 256 colours for a theme, the other way round when reversed. */
export function heatRamp(key: string, theme: ThemeName, reversed: boolean): Uint8ClampedArray {
  const stops = heatScheme(key).stops[theme];
  return buildRamp(reversed ? [...stops].reverse() : stops);
}

/** A chosen scheme and its direction. */
export interface HeatColours {
  scheme: string;
  reversed: boolean;
}

/**
 * The choice as it was stored, forgiving anything else: a scheme that no
 * longer exists, or text that is not a choice at all, gives the default.
 */
export function readHeatColours(stored: string | null): HeatColours {
  const start: HeatColours = { scheme: DEFAULT_SCHEME, reversed: false };
  if (stored === null) return start;
  try {
    const value: unknown = JSON.parse(stored);
    if (typeof value !== "object" || value === null) return start;
    const { scheme, reversed } = value as { scheme?: unknown; reversed?: unknown };
    return {
      scheme: typeof scheme === "string" ? heatScheme(scheme).key : DEFAULT_SCHEME,
      reversed: reversed === true,
    };
  } catch {
    return start;
  }
}
