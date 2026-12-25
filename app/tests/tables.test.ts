import { describe, expect, it } from "vitest";
import type { PopulationRow, ScaleRow } from "../src/engine/types";
import { arrange, conditionsLine, controlFor, heldColumns, startConditions, startOverlays, toggleBy, toggleWithin, withinOf } from "../src/state/conditions";
import { populationPaths, positiveOutcome, type PositiveReport, starterColumns, tableStat } from "../src/state/tables";

function row(id: number, name: string, parent: number | null): PopulationRow {
  return { id, name, parent, kind: "gate", gate: null, inverted: false, parameters: [], count: null } as unknown as PopulationRow;
}

describe("percent positive", () => {
  const report = (patch: Partial<PositiveReport>): PositiveReport =>
    ({ done: true, gated: 2, added: 2, moved: 0, columns: 1, notes: ["n"], ...patch }) as PositiveReport;

  it("says what was done, and that nothing was", () => {
    expect(positiveOutcome(report({})).text).toMatch(/^Gated the positive cells of 2 samples\./);
    expect(positiveOutcome(report({ added: 0, moved: 1, gated: 1 })).text).toMatch(/^Moved the gates for positive cells of 1 sample\./);
    expect(positiveOutcome(report({ done: false, added: 0, moved: 2 })).text).toBe("The gates for positive cells of 2 samples are where they belong already.");
    expect(positiveOutcome(report({ done: false, gated: 0 }))).toEqual({ text: "No sample got a gate for its positive cells.", notes: ["n"] });
  });
});

describe("table editor", () => {
  it("names each population by its path from the top of the tree", () => {
    const rows = [row(1, "Cells", null), row(2, "Single", 1), row(3, "Live", 2), row(4, "Beads", null)];
    expect(populationPaths(rows)).toEqual([["Cells"], ["Cells", "Single"], ["Cells", "Single", "Live"], ["Beads"]]);
  });

  it("starts a table from the populations or the stained markers", () => {
    const parameters = [
      { index: 0, name: "FSC-A", label: "Size" },
      { index: 1, name: "V450-A", label: "CD19" },
      { index: 2, name: "V450-H", label: "CD19" },
      { index: 3, name: "B530-A" },
      { index: 4, name: "tSNE_1", label: "t-SNE 1" },
      { index: 5, name: "Comp-V450-A", label: "CD19" },
    ] as unknown as ScaleRow[];
    const state = { paths: [["Cells"], ["Cells", "Live"]], picked: ["Cells"], parameters };
    expect(starterColumns("percent", state)).toEqual([
      { kind: "statistic", path: ["Cells"], stat: "freq_parent" },
      { kind: "statistic", path: ["Cells", "Live"], stat: "freq_parent" },
    ]);
    expect(starterColumns("medians", state)).toEqual([
      { kind: "statistic", path: ["Cells"], stat: "median", parameter: "Comp-V450-A" },
    ]);
    const bare = { paths: [], picked: [], parameters: [] };
    expect(starterColumns("percent", bare)).toEqual([]);
    expect(starterColumns("counts", bare)).toEqual([{ kind: "statistic", path: [], stat: "count" }]);
  });

  it("knows which statistics need a parameter", () => {
    expect(tableStat("count").parameter).toBe(false);
    expect(tableStat("median").parameter).toBe(true);
    expect(tableStat("nonsense").stat).toBe("count");
  });
});

describe("conditions", () => {
  const samples: { labels?: Record<string, string> }[] = [
    { labels: { Cells: "HeLa", Stain: "IgG", Dose: "10", Note: "a" } },
    { labels: { cells: "HeLa ", Stain: "PE", Dose: "2", Note: "b" } },
    { labels: { Cells: "K562", Stain: "PE", Dose: "10" } },
    {},
  ];

  it("start with the plate-map columns that wells share", () => {
    const columns = heldColumns(samples);
    expect(columns).toEqual([
      { name: "Cells", values: ["HeLa", "K562"], samples: 3 },
      { name: "Dose", values: ["2", "10"], samples: 3 },
      { name: "Note", values: ["a", "b"], samples: 2 },
      { name: "Stain", values: ["IgG", "PE"], samples: 3 },
    ]);
    expect(startConditions(columns)).toEqual({ by: ["Cells", "Dose", "Stain"] });
    expect(startConditions(heldColumns(samples.slice(0, 1)))).toEqual({ by: ["Cells", "Dose", "Note", "Stain"] });
  });

  it("keep the control in step with the columns", () => {
    const start = { by: ["Cells", "Dose", "Stain"], compare: { column: "Stain", control: "IgG" } };
    expect(withinOf(start)).toEqual(["Cells", "Dose"]);
    const fewer = toggleWithin(start, "Dose");
    expect(fewer.compare?.within).toEqual(["Cells"]);
    expect(toggleWithin(fewer, "Dose")).toEqual(start);
    expect(toggleWithin(fewer, "Cells").compare?.within).toEqual([]);
    expect(toggleBy(fewer, "Cells")).toEqual({ by: ["Dose", "Stain"], compare: { column: "Stain", control: "IgG", within: [] } });
    expect(toggleBy(start, "Stain")).toEqual({ by: ["Cells", "Dose"] });
    expect(toggleBy({ by: ["Cells"] }, "Dose")).toEqual({ by: ["Cells", "Dose"] });
    const own = controlFor(start, "PE", null);
    expect(own.compare?.controls).toEqual({ PE: null });
    expect(controlFor(own, "PE", undefined).compare?.controls).toEqual({});
  });
});

describe("a table by condition on screen", () => {
  const median = (path: string[]) => ({ kind: "statistic" as const, path, stat: "median", parameter: "PE" });
  const places = [
    { part: "condition" as const, column: null },
    ...[0, 1].flatMap((column) => (["mean", "sd", "n"] as const).map((part) => ({ part, column }))),
  ];
  const headers = ["Stain", ...["Cells/Live | Median (PE)", "Cells/Dead | Median (PE)"].flatMap((name) => ["Mean", "SD", "n"].map((part) => `${name} | ${part}`))];
  const columns = [median(["Cells", "Live"]), median(["Cells", "Dead"])];
  const row = (...cells: string[]) => ({ sample: null, label: "", cells });

  it("says the wells once and leaves out an SD that no condition has", () => {
    const rows = [row("IgG", "5", "", "1", "7", "", "1"), row("HER2", "9", "", "1", "8", "", "1")];
    const { held, wells, blocks, withoutSd } = arrange({ headers, rows }, places, columns);
    expect([held, wells, withoutSd]).toEqual([[0], 3, 2]);
    expect(blocks.map((block) => [block.label, block.parts])).toEqual([
      ["Live | Median (PE)", [{ name: "Mean", at: 1 }]],
      ["Dead | Median (PE)", [{ name: "Mean", at: 4 }]],
    ]);
  });

  it("keeps a number of wells that differs, and paths that tell two populations apart", () => {
    const rows = [row("IgG", "5", "", "1", "7", "1", "2"), row("HER2", "9", "1", "2", "8", "1", "2")];
    const two = [median(["A", "Live"]), median(["B", "Live"])];
    const named = headers.map((header) => header.replace("Cells/Live", "A/Live").replace("Cells/Dead", "B/Live"));
    const { wells, blocks } = arrange({ headers: named, rows }, places, two);
    expect(wells).toBe(6);
    expect(blocks.map((block) => block.label)).toEqual(["A/Live | Median (PE)", "B/Live | Median (PE)"]);
    expect(blocks.map((block) => block.parts.map((part) => part.name))).toEqual([["Mean", "SD", "n"], ["Mean", "SD"]]);
  });

  it("names a control only where rows have different ones", () => {
    const at = [{ part: "condition" as const, column: null }, { part: "control" as const, column: null }];
    const held = (other: string) => arrange({ headers: ["Stain", "Control"], rows: [row("HER2", "IgG"), row("HER3", other)] }, at, []).held;
    expect(held("IgG")).toEqual([0]);
    expect(held("")).toEqual([0, 1]);
  });

  it("is told in one line", () => {
    const by = ["Cells", "Stain", "Dose"];
    expect(conditionsLine({ by: ["Stain"] })).toBe("One row per Stain.");
    expect(conditionsLine({ by, compare: { column: "Stain", control: "IgG", as: "difference", controls: { HER3: null } } })).toBe(
      "One row per Cells, Stain and Dose. Difference from IgG with the same Cells and Dose, 1 with a control of its own or none.",
    );
  });
});

describe("overlays by condition", () => {
  it("begin with curves that colors can tell apart, and a plot for each of the next column", () => {
    const column = (name: string, count: number, samples = 96) => ({ name, samples, values: Array.from({ length: count }, (_, at) => `${at}`) });
    expect(startOverlays([column("Cell line", 12), column("Donor", 1), column("Stain", 8), column("Well name", 96)])).toEqual({
      curves: "Stain",
      plots: "Cell line",
    });
    expect(startOverlays([column("Dose", 6), column("Drug", 4)])).toEqual({ curves: "Dose", plots: "Drug" });
    expect(startOverlays([column("Compound", 40), column("Stain", 2)])).toEqual({ curves: "Stain", plots: "Compound" });
    expect(startOverlays([column("Stain", 1)])).toEqual({ curves: "Stain", plots: "" });
    expect(startOverlays([])).toEqual({ curves: "", plots: "" });
  });
});
