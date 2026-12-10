// What the signature chart draws: one line per stain and one per kind of
// autofluorescence, each over the detectors, with its brightest at 1.

import type { CompPreview, MatrixSpec } from "../../engine/types";
import { type ControlDraft, TINTS } from "../../state/comp";

export interface Series {
  key: string;
  label: string;
  /** One value per detector, 0 to 1. */
  values: number[];
  /** The series colour: 0 to TINTS - 1, or -1 for grey. */
  tint: number;
  /** A stain, or the cells' own glow. */
  kind: "stain" | "glow";
  /** The detector the line is marked at: a stain's own detector. */
  peak: number | null;
}

export interface Spectra {
  detectors: string[];
  series: Series[];
}

/** The CSS colour of a tint. */
export function tintColor(tint: number): string {
  return tint >= 0 && tint < TINTS ? `var(--comp-series-${tint + 1})` : "var(--comp-glow)";
}

/** A detector's name as an axis has room for it: without the "-A" of an area. */
export function shortDetector(name: string): string {
  return name.replace(/-[AHW]$/i, "");
}

/** A share of the peak as a percentage: "12.4", "100", "0". */
export function percent(value: number): string {
  const scaled = value * 100;
  if (Math.abs(scaled) < 0.05) return "0";
  return Math.abs(scaled - Math.round(scaled)) < 0.05 ? String(Math.round(scaled)) : scaled.toFixed(1);
}

function peakOf(values: readonly number[]): number | null {
  let best: number | null = null;
  values.forEach((value, at) => {
    if (best === null || value > (values[best] ?? 0)) best = at;
  });
  return best;
}

/** True for a matrix row that stands for autofluorescence and not for a stain. */
export function isGlow(label: string | null): boolean {
  return label !== null && /^(af\b|autofluor)/i.test(label.trim());
}

/** The lines of a preview: the stains of the controls, and the glow of the unstained ones. */
export function previewSpectra(preview: CompPreview, controls: readonly ControlDraft[]): Spectra {
  const series: Series[] = [];
  for (const row of preview.controls) {
    if (row.outcome !== "stain" || row.signal === null) continue;
    series.push({
      key: `stain-${row.sample}`,
      label: row.stain ?? row.name,
      values: row.signal,
      tint: controls.find((control) => control.sample === row.sample)?.tint ?? -1,
      kind: "stain",
      peak: row.detector,
    });
  }
  if (preview.autofluorescence !== null) {
    for (const signature of preview.autofluorescence.signatures) {
      series.push({
        key: `glow-${signature.label}`,
        label: signature.label,
        values: signature.signal,
        tint: -1,
        kind: "glow",
        peak: null,
      });
    }
  } else {
    for (const row of preview.controls) {
      if (row.outcome !== "unstained" || row.signal === null) continue;
      series.push({
        key: `glow-${row.sample}`,
        label: `Unstained (${row.name})`,
        values: row.signal,
        tint: -1,
        kind: "glow",
        peak: null,
      });
    }
  }
  return { detectors: preview.detectors.map((detector) => detector.name), series };
}

/** The lines of a stored matrix: its rows. */
export function matrixSpectra(matrix: MatrixSpec): Spectra {
  const columns = matrix.detectors.length;
  let stains = 0;
  const series = matrix.outputs.map((output, row): Series => {
    const values = matrix.values.slice(row * columns, (row + 1) * columns);
    const glow = isGlow(output.label);
    const named = matrix.detectors.indexOf(output.detector);
    // Stains take the colours in the order of their rows, and the ninth on is grey.
    const tint = glow || stains >= TINTS ? -1 : stains;
    if (!glow) stains++;
    return {
      key: `row-${row}`,
      label: output.label ?? output.detector,
      values,
      tint,
      kind: glow ? "glow" : "stain",
      peak: glow ? null : named >= 0 ? named : peakOf(values),
    };
  });
  return { detectors: matrix.detectors, series };
}

/** The tint of each row of a matrix, by the row's position, taken from the lines drawn for it. */
export function rowTints(matrix: MatrixSpec, spectra: Spectra): number[] {
  const stains = spectra.series.filter((line) => line.kind === "stain");
  let next = 0;
  return matrix.outputs.map((output) => {
    if (isGlow(output.label)) return -1;
    const line = stains[next++];
    return line?.tint ?? -1;
  });
}

/** What a matrix holds, in words: "3 stains and 2 autofluorescence signatures over 44 detectors". */
export function describeMatrix(matrix: MatrixSpec): string {
  const glow = matrix.outputs.filter((output) => isGlow(output.label)).length;
  const stains = matrix.outputs.length - glow;
  const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;
  const parts = [count(stains, "stain", "stains")];
  if (glow > 0) parts.push(count(glow, "autofluorescence signature", "autofluorescence signatures"));
  return `${parts.join(" and ")} over ${count(matrix.detectors.length, "detector", "detectors")}`;
}
