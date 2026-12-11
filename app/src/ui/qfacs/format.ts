// Numbers as the qFACS screen shows them.

/** Three significant figures, as the results workbook rounds antigens per cell. */
export function sig3(value: number): number {
  if (value === 0 || !Number.isFinite(value)) return value;
  const digits = 2 - Math.floor(Math.log10(Math.abs(value)));
  const scale = 10 ** digits;
  return Math.round(value * scale) / scale;
}

/** A count or ABC: whole, with thousands separators. */
export function whole(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value))
    return "–";
  return Math.round(value).toLocaleString("en-US");
}

/** A number with `digits` significant figures, without needless zeros. */
export function short(value: number | null | undefined, digits = 3): string {
  if (value === null || value === undefined || !Number.isFinite(value))
    return "–";
  return Number(value.toPrecision(digits)).toLocaleString("en-US", {
    maximumFractionDigits: 6,
  });
}

/** Flags as one line, each once; "OK" for none. */
export function flagText(flags: readonly string[]): string {
  const unique = [...new Set(flags)];
  return unique.length === 0 ? "OK" : unique.join("; ");
}
