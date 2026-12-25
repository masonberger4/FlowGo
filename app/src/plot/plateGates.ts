// What "Auto gate plate" starts with: the usual first gates of a plate and
// the parameters each is usually placed on, guessed from their names.

import type { AutoKind, AutoPlateReport, AutoStepSpec, AutoTightness, LiveLines } from "../engine/types";
import { plural } from "../ui/gateTree";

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
  /** True for a compensated, unmixed or derived parameter. */
  calculated?: boolean;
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
 *
 * The assistant's tool starts from the same rule (`usual_steps` in
 * crates/flowgo-app/src/auto.rs); one file of cases holds both to it.
 */
export function usualRows(parameters: readonly Named[]): AutoRow[] {
  const find = (test: (parameter: Named) => boolean) => parameters.find(test)?.index ?? -1;
  const forward = find((p) => FORWARD.test(p.name) && ends(p.name, "A"));
  const side = find((p) => SIDE.test(p.name) && ends(p.name, "A"));
  const forwardName = parameters.find((p) => p.index === forward)?.name ?? "";
  const stem = forwardName.replace(/-A$/i, "");
  const partner = (letter: string) => find((p) => forward >= 0 && p.name.toLowerCase() === `${stem}-${letter}`.toLowerCase());
  const narrow = partner("W") >= 0 ? partner("W") : partner("H");
  const dyed = (p: Named) =>
    !FORWARD.test(p.name) && !SIDE.test(p.name) && ends(p.name, "A") && (VIABILITY.test(p.label ?? "") || VIABILITY.test(p.name));
  // Where a matrix gives the dye's own amount, that is used in place of the detector.
  const unmixed = find((p) => p.calculated === true && dyed(p));
  const dye = unmixed >= 0 ? unmixed : find(dyed);
  return [
    { kind: "cells", name: "Cells", hint: "The main cluster, without debris", on: forward >= 0 && side >= 0, x: forward, y: side },
    { kind: "single_cells", name: "Single Cells", hint: "The main band, without doublets", on: forward >= 0 && narrow >= 0, x: forward, y: narrow },
    { kind: "live", name: "Live", hint: "Little viability dye (X) for the scatter (Y)", on: dye >= 0 && side >= 0, x: dye, y: side >= 0 ? side : forward },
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

/**
 * The rows that are switched on, as the engine takes them, with outlines
 * this tight. The live gate lies in the gap between live and dead cells and
 * has no outline to widen.
 */
export function stepsOf(rows: readonly AutoRow[], tightness: AutoTightness = "usual"): AutoStepSpec[] {
  return rows
    .filter((row) => row.on)
    .map(({ kind, name, x, y }) => (kind === "live" ? { kind, name, x, y } : { kind, name, x, y, tightness }));
}

/** How tight the outlines can be, and what each choice does. */
export const TIGHTNESS: readonly { value: AutoTightness; name: string; hint: string }[] = [
  { value: "loose", name: "Loose", hint: "Keeps more of the sparse events around each cluster." },
  { value: "usual", name: "Usual", hint: "Sits about where hand-drawn gates do." },
  { value: "tight", name: "Tight", hint: "Keeps only the dense middle of each cluster." },
];

type Outcome = Pick<AutoPlateReport, "gated" | "shared" | "lone" | "borrowed" | "off_scale" | "live_lines" | "review" | "skipped">;

/** What the live gates of a plate's cell lines follow, in words. */
function lineNotes(found: LiveLines | null): string[] {
  if (found === null || found.column === null) return [];
  const { lines, unnamed } = found;
  const own = lines.filter((line) => line.own).length;
  const few = lines.filter((line) => !line.own && line.kept_percent < 50).map((line) => line.value);
  const others = lines.filter((line) => !line.own && line.kept_percent >= 50).map((line) => line.value);
  const notes = [`The live gate has a line of its own for ${own} of ${plural(lines.length, "cell line", "cell lines")} (${found.column}).`];
  if (others.length > 0) {
    notes.push(`No clear gap between live and dead cells, so these follow the whole plate: ${others.join(", ")}.`);
  }
  if (few.length > 0) {
    notes.push(
      `Nearly all cells took up some dye, and the dye does not say whether they are alive. The live gate follows the whole plate and leaves most of them out: ${few.join(", ")}.`,
    );
  }
  if (unnamed > 0) {
    notes.push(`${plural(unnamed, "sample has", "samples have")} no ${found.column} and ${unnamed === 1 ? "follows" : "follow"} the whole plate.`);
  }
  return notes;
}

/** What a gated plate comes to: one line, and the lines behind "Details". */
export function autoOutcome({ gated, shared, lone, borrowed, off_scale, live_lines, review, skipped }: Outcome): { text: string; notes: string[] } {
  const looked = new Set(review.map((entry) => entry.sample)).size;
  const notes: string[] = [];
  if (looked > 0) {
    notes.push('To see them, click "worth a look" above the sample list. Those whose gate changes the results most come first.');
  }
  if (shared > 0) {
    notes.push(`${plural(shared, "sample has", "samples have")} too few events for gates of their own and share the plate's.`);
  }
  if (lone > 0) {
    notes.push("No dead cells stand apart from the live ones, so the live gates are set by the width of the live cluster.");
  }
  if (borrowed > 0) {
    notes.push(`${plural(borrowed, "sample shows", "samples show")} no live and dead groups apart, so the live gate goes where the other samples have their gap.`);
  }
  notes.push(...lineNotes(live_lines));
  for (const off of off_scale) {
    const cells = `${plural(off.cells, "cell is", "cells are")} too bright for the instrument in ${off.detectors.join(", ")}, and unmixing gets the viability dye of such cells wrong.`;
    notes.push(
      off.read_on.length > 0
        ? `${cells} The live gate reads their dye on ${off.read_on.join(", ")} instead and keeps ${off.kept.toLocaleString("en-US")} of them.`
        : `${cells} No detector shows the dye alone, so the live gate leaves them out.`,
    );
  }
  for (const entry of skipped.slice(0, 5)) notes.push(`${entry.name} was left as it was. ${entry.reason}`);
  if (skipped.length > 5) {
    notes.push(`${plural(skipped.length - 5, "more sample was", "more samples were")} left as they were.`);
  }
  if (gated === 0) return { text: "No sample was auto gated.", notes };
  const done = `Auto gated ${plural(gated, "sample", "samples")}.`;
  return { text: looked > 0 ? `${done} ${looked.toLocaleString("en-US")} ${looked === 1 ? "is" : "are"} worth a look.` : done, notes };
}
