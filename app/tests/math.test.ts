import { describe, expect, it } from "vitest";
import { type MathReply, MathStore, mathText } from "../src/state/math";
import type { Store } from "../src/state/store";

const reply = (title: string): MathReply => ({
  title,
  place: "Cells · A01",
  formula: "a ÷ b",
  inputs: [
    { name: "a", value: "6", open: null },
    { name: "b", value: null, open: null },
  ],
  tables: [],
  steps: [{ what: "Divide", math: "6 ÷ 4", result: "1.5" }],
  result: "1.5",
  notes: ["Said once."],
  event: null,
});

describe("mathText", () => {
  it("writes the formula, the inputs, the steps and the result", () => {
    expect(mathText(reply("Share"))).toBe(
      "Share\nCells · A01\nFormula\ta ÷ b\n\nInputs\na\t6\nb\tempty\n\nSteps\nDivide\t6 ÷ 4\t1.5\n\nResult\t1.5\nSaid once.\n",
    );
  });
});

describe("mathText with tables", () => {
  it("writes each table with its rows and totals", () => {
    const table = {
      title: "Detectors",
      about: "How to read it.",
      columns: ["Detector", "Value"],
      rows: [{ cells: ["B1", "2"], open: null }],
      totals: [["Together", "2"]],
    };
    expect(mathText({ ...reply("PE"), tables: [table] })).toContain(
      "\n\nDetectors\nHow to read it.\nDetector\tValue\nB1\t2\nTogether\t2\n\nSteps\n",
    );
  });
});

describe("MathStore", () => {
  it("steps to another event in place, showing the one before until it is there", async () => {
    const calls: { args: unknown; answer: (math: MathReply) => void }[] = [];
    const call = (_: string, args: unknown) => new Promise((answer) => calls.push({ args, answer }));
    const store = new MathStore({ host: { call } } as unknown as Store);
    store.show({ command: "math.event", args: { sample: 1, parameter: 9 } });
    calls[0]?.answer(reply("Event 5"));
    await Promise.resolve();
    store.toEvent(6);
    expect(calls[1]?.args).toEqual({ sample: 1, parameter: 9, event: 6 });
    expect(store.get().pages.map((page) => [page.math?.title, page.busy])).toEqual([["Event 5", true]]);
    calls[1]?.answer(reply("Event 6"));
    await Promise.resolve();
    expect(store.get().pages.map((page) => [page.math?.title, page.busy])).toEqual([["Event 6", false]]);
  });

  it("goes to an input and back, and drops an answer that comes after closing", async () => {
    const waiting: ((math: MathReply) => void)[] = [];
    const main = { host: { call: () => new Promise((resolve) => waiting.push(resolve)) } } as unknown as Store;
    const store = new MathStore(main);
    const titles = () => store.get().pages.map((page) => page.math?.title ?? null);

    store.show({ command: "math.stat", args: {} });
    waiting[0]?.(reply("CV"));
    await Promise.resolve();
    store.follow({ command: "math.stat", args: {} });
    expect(titles()).toEqual(["CV", null]);
    store.back();
    waiting[1]?.(reply("Mean"));
    await Promise.resolve();
    expect(titles()).toEqual(["CV"]);

    store.close();
    expect(store.get().pages).toEqual([]);
  });
});
