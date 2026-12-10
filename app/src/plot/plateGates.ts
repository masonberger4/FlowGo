// What "Auto gate plate" starts with: the usual first gates of a plate and
// the parameters each is usually placed on, guessed from their names.

import type { AutoKind, AutoStepSpec } from "../engine/types";

/** One gate the plate can be given, as the dialog shows it. */
export interface AutoRow {
  kind: AutoKind;
  name: string;
  /** What it looks for, in a few words. */
  hint: string;
  /** Whether it is placed. */
  on: boolean;
  /** Positions in the sample's parameter list, or -1 where none could be guessed. */
  x: number;
  y: number;
}

interface Named {
  index: number;
  name: string;
  label?: string | null;
}

/** Forward scatter and side scatter, as BD (FSC, SSC) and the ZE5 (FS00, SS01) name them. */
const FORWARD = /^(FSC|FS\d+)\b/i;
const SIDE = /^(SSC|SS\d+)\b/i;
const VIABILITY = /live|dead|viab|zombie|fvs|fvd|l\/d|\bld\b|7-?aad|dapi|\bpi\b|sytox|draq7/i;

const ends = (name: string, letter: string) => new RegExp(`-${letter}$`, "i").test(name);

/**
 * The series a plate starts with: cells on forward against side scatter
 * area, single cells on forward scatter area against its width or height,
 * and live cells on a viability dye. A gate whose parameters cannot be
 * found by name starts switched off, and so does the live gate unless a
 * parameter is named or labelled as a viability dye.
 */
export function usualRows(parameters: readonly Named[]): AutoRow[] {
  const find = (test: (parameter: Named) => boolean) => parameters.find(test)?.index ?? -1;
  const forward = find((p) => FORWARD.test(p.name) && ends(p.name, "A"));
  const side = find((p) => SIDE.test(p.name) && ends(p.name, "A"));
  const forwardName = parameters.find((p) => p.index === forward)?.name ?? "";
  const stem = forwardName.replace(/-A$/i, "");
  const partner = (letter: string) => find((p) => forward >= 0 && p.name.toLowerCase() === `${stem}-${letter}`.toLowerCase());
  const narrow = partner("W") >= 0 ? partner("W") : partner("H");
  const dye = find(
    (p) => !FORWARD.test(p.name) && !SIDE.test(p.name) && ends(p.name, "A") && (VIABILITY.test(p.label ?? "") || VIABILITY.test(p.name)),
  );
  return [
    { kind: "cells", name: "Cells", hint: "The main cluster, without debris", on: forward >= 0 && side >= 0, x: forward, y: side },
    { kind: "single_cells", name: "Single Cells", hint: "The main band, without doublets", on: forward >= 0 && narrow >= 0, x: forward, y: narrow },
    { kind: "live", name: "Live", hint: "The dim side of a viability dye on X", on: dye >= 0 && side >= 0, x: dye, y: side >= 0 ? side : forward },
  ];
}

/** Why the rows cannot be run as they are, or null when they can. */
export function rowsProblem(rows: readonly AutoRow[]): string | null {
  const on = rows.filter((row) => row.on);
  if (on.length === 0) return "Choose at least one gate.";
  for (const row of on) {
    if (row.x < 0 || row.y < 0) return `Choose both parameters for ${row.name}.`;
    if (row.x === row.y) return `${row.name} needs two different parameters.`;
  }
  return null;
}

/** The rows that are switched on, as the engine takes them. */
export function stepsOf(rows: readonly AutoRow[]): AutoStepSpec[] {
  return rows.filter((row) => row.on).map(({ kind, name, x, y }) => ({ kind, name, x, y }));
}
