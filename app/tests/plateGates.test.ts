import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { autoOutcome, rowsProblem, stepsOf, usualRows } from "../src/plot/plateGates";

const list = (names: [string, string?][]) => names.map(([name, label], index) => ({ index, name, label }));

describe("the gates a plate starts with", () => {
  it("finds scatter area, width and a viability dye by name", () => {
    const rows = usualRows(
      list([["Time"], ["FSC-A"], ["FSC-H"], ["FSC-W"], ["SSC (Violet)-A"], ["B1 (530)-A", "CD3"], ["V7 (780)-A", "Live Dead"]]),
    );
    expect(rows.map((row) => [row.kind, row.on, row.x, row.y])).toEqual([
      ["cells", true, 1, 4],
      ["single_cells", true, 1, 3],
      ["live", true, 6, 4],
    ]);
    expect(rowsProblem(rows)).toBeNull();
    expect(stepsOf(rows)).toEqual([
      { kind: "cells", name: "Cells", x: 1, y: 4, tightness: "usual" },
      { kind: "single_cells", name: "Single Cells", x: 1, y: 3, tightness: "usual" },
      { kind: "live", name: "Live", x: 6, y: 4 },
    ]);
    // The live gate is a line in a gap: there is no outline to tighten.
    expect(stepsOf(rows, "tight").map((step) => step.tightness)).toEqual(["tight", "tight", undefined]);
  });

  it("uses height where there is no width, and reads the other maker's scatter names", () => {
    const rows = usualRows(list([["FS00-A"], ["FS00-H"], ["SS01-A"], ["FL12-A", "GFP"], ["FL21-A"]]));
    expect(rows.map((row) => [row.on, row.x, row.y])).toEqual([
      [true, 0, 2],
      [true, 0, 1],
      // No parameter says it is a viability dye, so the live gate waits to be given one.
      [false, -1, 2],
    ]);
    expect(stepsOf(rows).map((step) => step.kind)).toEqual(["cells", "single_cells"]);
  });

  it("agrees with the engine's own rule", () => {
    interface Case {
      about: string;
      parameters: { name: string; label?: string; calculated?: boolean }[];
      steps: [string, number, number][];
    }
    const file = new URL("../../crates/flowgo-app/tests/data/usual-gates.json", import.meta.url);
    for (const { about, parameters, steps } of JSON.parse(readFileSync(file, "utf8")) as Case[]) {
      const rows = usualRows(parameters.map((parameter, index) => ({ ...parameter, index }))).filter((row) => row.on);
      expect(rows.map((row) => [row.kind, row.x, row.y]), about).toEqual(steps);
    }
  });

  it("says what is missing before anything is run", () => {
    const rows = usualRows(list([["B530-A"], ["R670-A"]]));
    expect(rows.every((row) => !row.on)).toBe(true);
    expect(rowsProblem(rows)).toBe("Choose at least one gate.");
    const live = rows.map((row) => (row.kind === "live" ? { ...row, on: true } : row));
    expect(rowsProblem(live)).toBe("Choose both parameters for Live.");
    const same = live.map((row) => ({ ...row, x: 0, y: 0 }));
    expect(rowsProblem(same)).toBe("Live needs two different parameters.");
  });
});

describe("what a gated plate comes to", () => {
  const none = { gated: 96, shared: 0, lone: 0, borrowed: 0, off_scale: [], live_lines: null, review: [], skipped: [] };
  const entry = (sample: number, gate = "Cells") => ({ sample, name: `Well ${sample}`, gate, reason: "Why." });

  it("says only that it is done when every gate fits", () => {
    expect(autoOutcome(none)).toEqual({ text: "Auto gated 96 samples.", notes: [] });
    expect(autoOutcome({ ...none, gated: 0 }).text).toBe("No sample was auto gated.");
  });

  it("counts the samples to look at and says where they are listed", () => {
    const outcome = autoOutcome({ ...none, review: [entry(1), entry(1, "Live"), entry(2)] });
    expect(outcome.text).toBe("Auto gated 96 samples. 2 are worth a look.");
    expect(outcome.notes).toEqual([
      'To see them, click "worth a look" above the sample list. Those whose gate changes the results most come first.',
    ]);
    expect(autoOutcome({ ...none, gated: 1, review: [entry(1)] }).text).toBe("Auto gated 1 sample. 1 is worth a look.");
  });

  it("does not take a plate without dead cells for one to look at", () => {
    const outcome = autoOutcome({ ...none, lone: 96 });
    expect(outcome.text).toBe("Auto gated 96 samples.");
    expect(outcome.notes).toHaveLength(1);
  });

  it("does not say that no sample shows a gap when some do", () => {
    expect(autoOutcome({ ...none, lone: 96 }).notes[0]).toContain("No sample shows");
    expect(autoOutcome({ ...none, lone: 90 }).notes[0]).toContain("Too few samples show live and dead cells apart to go by, so the live gates of 90 samples");
  });

  it("says what the live gate does with cells too bright for the instrument", () => {
    const off = { parameter: "Live/Dead, off-scale cells corrected", dye: "Comp-V5-A", samples: 4, cells: 1200, kept: 300, detectors: ["B5-A"], read_on: ["V4-A", "V5-A"] };
    expect(autoOutcome({ ...none, off_scale: [off] }).notes[0]).toContain("reads their dye on V4-A, V5-A instead and keeps 300 of them");
    expect(autoOutcome({ ...none, off_scale: [{ ...off, kept: 0, read_on: [] }] }).notes[0]).toContain("so the live gate leaves them out");
  });

  it("names the cell lines whose live gate follows the whole plate", () => {
    const line = (value: string, own: boolean, kept_percent: number) => ({ value, own, kept_percent, samples: 8 });
    const live_lines = {
      column: "Cell line",
      asked: false,
      columns: [],
      lines: [line("Line A", true, 90), line("Line B", false, 97), line("Line C", false, 2)],
      unnamed: 1,
      notes: ["Nearly all cells of Line C took up the dye and count as dead."],
    };
    const { notes } = autoOutcome({ ...none, live_lines });
    expect(notes[0]).toBe("The live gate has a line of its own for 1 of 3 cell lines (Cell line).");
    expect(notes[1]).toMatch(/follow the whole plate: Line B\.$/);
    expect(notes[2]).toBe("Nearly all cells of Line C took up the dye and count as dead.");
    expect(notes[3]).toBe("1 sample has no Cell line and follows the whole plate.");
    expect(autoOutcome({ ...none, live_lines: { ...live_lines, column: null, lines: [], unnamed: 0, notes: [] } }).notes).toEqual([]);
    // Without a plate map a note may still hold for all the samples.
    const note = "All cells of these samples lie in one group on the dye.";
    expect(autoOutcome({ ...none, live_lines: { ...live_lines, column: null, lines: [], notes: [note] } }).notes).toEqual([note]);
  });

  it("says when live gates follow the other samples", () => {
    const outcome = autoOutcome({ ...none, borrowed: 3 });
    expect(outcome.text).toBe("Auto gated 96 samples.");
    expect(outcome.notes).toEqual([
      "3 samples show no live and dead groups apart, so the live gate goes where the other samples have their gap.",
    ]);
  });
});
