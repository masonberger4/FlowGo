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
  steps: [{ what: "Divide", math: "6 ÷ 4", result: "1.5" }],
  result: "1.5",
  notes: ["Said once."],
});

describe("mathText", () => {
  it("writes the formula, the inputs, the steps and the result", () => {
    expect(mathText(reply("Share"))).toBe(
      "Share\nCells · A01\nFormula\ta ÷ b\n\nInputs\na\t6\nb\tempty\n\nSteps\nDivide\t6 ÷ 4\t1.5\n\nResult\t1.5\nSaid once.\n",
    );
  });
});

describe("MathStore", () => {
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
