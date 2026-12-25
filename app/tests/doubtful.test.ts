import { expect, it } from "vitest";
import type { SampleRow } from "../src/engine/types";
import { bySample, type DoubtfulGate, effectLine, effectText, movesText, notesOn } from "../src/state/doubtful";
import { sortByRank } from "../src/ui/samples";

const gate = (sample: number, name: string, moves: number | null, events = 500): DoubtfulGate => ({
  sample,
  population: 10 * sample,
  gate: name,
  reason: "Why.",
  effect: moves === null ? null : { inside: "Live", events, stain: "PE", with: 5200, without: 1100, moves },
});

it("keeps the engine's order, a sample standing where its first gate does", () => {
  const { gates, order } = bySample([gate(7, "Live", 30), gate(3, "Live", 12), gate(7, "Cells", 2), gate(5, "Cells", null)]);
  expect(gates.get(7)?.map((row) => row.gate)).toEqual(["Live", "Cells"]);
  const samples = [3, 5, 7].map((id) => ({ id }) as SampleRow);
  expect(sortByRank(samples, order, false).map((row) => row.id)).toEqual([7, 3, 5]);
  expect(sortByRank(samples, order, true).map((row) => row.id)).toEqual([5, 3, 7]);
});

it("says what a gate changes", () => {
  const live = gate(1, "Live", 12.34);
  expect(effectLine(live)).toBe("Live · PE 5,200, without it 1,100");
  expect(effectLine(gate(1, "Cells", null))).toBe("Cells");
  expect(live.effect && effectText(live.effect)).toBe("Median of PE in Live: 5,200 with this gate, 1,100 without it.");
  const few = gate(1, "Live", 12, 36).effect;
  expect(few && effectText(few)).toContain("Only 36 events are in it.");
  expect([movesText(12.34), movesText(0.02)]).toEqual(["12.3%", "0%"]);
});

it("keeps the notes on the samples shown", () => {
  const notes = [
    { note: "Line A", samples: [1, 2, 3] },
    { note: "Line B", samples: [4, 5] },
  ];
  expect(notesOn(notes, new Set([2, 3, 9]))).toEqual([{ note: "Line A", samples: [2, 3] }]);
});
