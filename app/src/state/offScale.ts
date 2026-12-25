// Numbers that rest on cells too bright for the instrument, as the engine
// marks them in a table's preview (crates/flowgo-app/src/off_scale_results.rs).

/** Which way a number can be off because of such cells. */
export type Limit = "at_least" | "at_most" | "unsure";

/** What one cell of a preview rests on. */
export interface CellMark {
  /** The cell's position in the row. */
  cell: number;
  /** The cells off scale among those behind it, in percent. A comparison with a control has none. */
  percent?: number;
  limit?: Limit;
  /** What to know of the number, in a sentence. */
  why: string;
}

/** The sign before the number (`Limit::sign` in the engine). */
export function limitSign(limit: Limit | undefined): string {
  if (limit === undefined) return "";
  return { at_least: "≥ ", at_most: "≤ ", unsure: "~ " }[limit];
}

/** The share of cells off scale, for beside the number. */
export function shareText({ percent }: CellMark): string {
  return percent === undefined ? "" : `${Math.round(percent)}% off scale`;
}
