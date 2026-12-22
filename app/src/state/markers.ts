// Which parameters measure a stain, for the analyses that suggest some and
// for the order the parameters of a sample are listed in.

/**
 * What a cytometer records beside its fluorescence: scatter, time, and the
 * bookkeeping of an event, such as the A8's sort position and saturation
 * flags.
 */
const NOT_A_MARKER =
  /^(fsc|ssc|lightloss|time|width|height|event|saturated|sorted$|row$|column$|phaseoffset$|spectraleventwidth$|mergedtriggercount$)/i;

export function isMarker(name: string): boolean {
  return !NOT_A_MARKER.test(name.trim());
}

/** The name a stain was given, or null for a parameter without one. */
export function stainOf(parameter: { name: string; label?: string }): string | null {
  const label = parameter.label?.trim() ?? "";
  return label === "" || label === parameter.name || !isMarker(parameter.name) ? null : label;
}

/** The name of a result FlowGo added to a sample, such as a t-SNE axis. */
export const RESULT = /^(tsne_|umap_|flowsom_)/i;

/**
 * One parameter for each stained marker, in the order of the sample: its
 * area, and the compensated parameter in place of the detector it is
 * named after.
 */
export function stainedMarkers<T extends { name: string; label?: string }>(rows: readonly T[]): T[] {
  const names = new Set(rows.map((row) => row.name));
  return rows.filter(
    (row) =>
      stainOf(row) !== null && !/-[HW]$/i.test(row.name.trim()) && !RESULT.test(row.name) && !names.has(`Comp-${row.name}`),
  );
}

export interface ParameterSection<T> {
  title: string;
  /** It starts closed: what is in it is seldom put on an axis. */
  folded: boolean;
  rows: T[];
}

/**
 * A sample's parameters as they are listed to pick from: the stained
 * markers by stain, scatter, then two folded sections with the rest.
 * Sections with nothing in them are left out.
 */
export function parameterSections<T extends { name: string; label?: string }>(rows: readonly T[]): ParameterSection<T>[] {
  const stained: T[] = [];
  const scatter: T[] = [];
  const pulse: T[] = [];
  const other: T[] = [];
  for (const row of rows) {
    if (/-[HW]$/i.test(row.name.trim())) pulse.push(row);
    else if (/^(fsc|ssc|lightloss)/i.test(row.name.trim())) scatter.push(row);
    else if (stainOf(row) !== null) stained.push(row);
    else other.push(row);
  }
  // "CD4" comes before "CD19".
  stained.sort((a, b) => (stainOf(a) ?? "").localeCompare(stainOf(b) ?? "", "en", { numeric: true, sensitivity: "base" }));
  return [
    { title: "Stained markers", folded: false, rows: stained },
    { title: "Scatter", folded: false, rows: scatter },
    { title: "Height and width (-H, -W)", folded: true, rows: pulse },
    // In a file that names no stains this is where the detectors are.
    { title: "Unstained and other", folded: stained.length > 0, rows: other },
  ].filter((section) => section.rows.length > 0);
}
