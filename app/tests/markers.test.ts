import { describe, expect, it } from "vitest";
import { parameterSections, stainOf } from "../src/state/markers";

const sections = (...rows: [string, string?][]) =>
  parameterSections(rows.map(([name, label]) => (label === undefined ? { name } : { name, label }))).map((section) => [
    section.title,
    section.folded,
    section.rows.map((row) => row.name),
  ]);

describe("the sections of a sample's parameters", () => {
  it("lists stains first, by stain, then scatter, and folds the rest", () => {
    expect(
      sections(
        ["Time"],
        ["FSC-A"],
        ["FSC-H"],
        ["SSC-A"],
        ["V450-A", "CD19 BV421"],
        ["V450-H", "CD19 BV421"],
        ["B530-A", "CD4 FITC"],
        ["B530-W", "CD4 FITC"],
        ["R670-A"],
        ["Saturated", "Saturated events"],
      ),
    ).toEqual([
      ["Stained markers", false, ["B530-A", "V450-A"]],
      ["Scatter", false, ["FSC-A", "SSC-A"]],
      ["Height and width (-H, -W)", true, ["FSC-H", "V450-H", "B530-W"]],
      ["Unstained and other", true, ["Time", "R670-A", "Saturated"]],
    ]);
  });

  it("leaves the detectors in sight in a file that names no stains", () => {
    expect(sections(["FSC-A"], ["PE-A", "PE-A"], ["Time"])).toEqual([
      ["Scatter", false, ["FSC-A"]],
      ["Unstained and other", false, ["PE-A", "Time"]],
    ]);
  });

  it("takes a label for a stain only where it says more than the name", () => {
    expect(stainOf({ name: "B530-A", label: " CD3 " })).toBe("CD3");
    expect(stainOf({ name: "B530-A", label: " " })).toBeNull();
    expect(stainOf({ name: "FSC-A", label: "Size" })).toBeNull();
  });
});
