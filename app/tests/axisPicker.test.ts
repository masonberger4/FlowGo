import { describe, expect, it } from "vitest";
import { matching } from "../src/plot/AxisPicker";

const choices = ["FSC-A", "SSC-A", "B7 (605)-H", "V6 (515)-A · CD4 BV510", "Comp-B7 (605)-A"].map((title, value) => ({
  value,
  title,
}));
const found = (typed: string) => matching(choices, typed).map((choice) => choice.title);

describe("the list of an axis's parameters", () => {
  it("lists everything until something is typed", () => {
    expect(found("")).toHaveLength(choices.length);
    expect(found("   ")).toHaveLength(choices.length);
  });

  it("finds a part of a name or of a label, in any case", () => {
    expect(found("ssc")).toEqual(["SSC-A"]);
    expect(found("cd4")).toEqual(["V6 (515)-A · CD4 BV510"]);
    expect(found("(605)")).toEqual(["B7 (605)-H", "Comp-B7 (605)-A"]);
    expect(found("zz")).toEqual([]);
  });

  it("wants every word that is typed, in any order", () => {
    expect(found("605 comp")).toEqual(["Comp-B7 (605)-A"]);
    expect(found("b7 -h")).toEqual(["B7 (605)-H"]);
    expect(found("b7 cd4")).toEqual([]);
  });
});
