import { describe, expect, it } from "vitest";
import type { CompPreview, MatrixRow, MatrixSpec, SampleRow } from "../src/engine/types";
import { type ControlDraft, freeTint, freshName, guessUse, mapEntries, notReady, otherwiseNamed, specs, takenFromMap, TINTS, withControls, withProposed } from "../src/state/comp";
import {
  describeMatrix,
  isGlow,
  matrixSpectra,
  percent,
  previewSpectra,
  rowTints,
  shortDetector,
  tintColor,
} from "../src/ui/comp/series";

function sample(id: number, name: string): SampleRow {
  return {
    id,
    name,
    path: `/data/${name}`,
    events: 1000,
    bytes: 1,
    well: null,
    plate: null,
    cytometer: null,
    date: null,
    panel: "p",
    parameters: 9,
    missing: false,
  };
}

const samples = [sample(1, "PE.fcs"), sample(2, "Unstained cells.fcs"), sample(3, "APC.fcs"), sample(4, "Blank beads.fcs")];

describe("controls", () => {
  it("guesses a control's use from its name", () => {
    expect(guessUse("A01 Unstained.fcs")).toBe("unstained");
    expect(guessUse("cells only")).toBe("unstained");
    expect(guessUse("PE single stain.fcs")).toBe("stain");
  });

  it("adds each sample once, with a colour for every stain and none for an unstained control", () => {
    const controls = withControls([], [1, 2, 3, 1, 99], samples);
    expect(controls.map((control) => [control.sample, control.use, control.tint])).toEqual([
      [1, "stain", 0],
      [2, "unstained", -1],
      [3, "stain", 1],
    ]);
    // A colour that was given back is taken again, so the others keep theirs.
    const without = controls.filter((control) => control.sample !== 1);
    expect(freeTint(without)).toBe(0);
    expect(withControls(without, [4, 1], samples).at(-1)).toMatchObject({ sample: 1, tint: 0 });
  });

  it("runs out of colours at the ninth stain and draws it in grey", () => {
    const many: ControlDraft[] = Array.from({ length: TINTS }, (_, tint) => ({
      sample: 100 + tint,
      use: "stain",
      stain: "",
      detector: null,
      tint,
    }));
    expect(freeTint(many)).toBe(-1);
    expect(tintColor(-1)).toBe("var(--comp-glow)");
    expect(tintColor(0)).toBe("var(--comp-series-1)");
  });

  it("sends only what the person set", () => {
    const controls: ControlDraft[] = [
      { sample: 1, use: "stain", stain: " PE ", detector: "B2-A", tint: 0 },
      { sample: 2, use: "unstained", stain: "left over", detector: "B1-A", tint: -1 },
      { sample: 3, use: "auto", stain: "", detector: null, tint: 1 },
    ];
    expect(specs(controls)).toEqual([
      { sample: 1, use: "stain", stain: "PE", detector: "B2-A" },
      { sample: 2, use: "unstained" },
      { sample: 3, use: "auto" },
    ]);
  });

  it("says why a matrix cannot be built yet", () => {
    expect(notReady([])).toMatch(/Add the control samples/);
    expect(notReady(withControls([], [2], samples))).toMatch(/carries a stain/);
    expect(notReady(withControls([], [1, 2], samples))).toBeNull();
  });

  it("names a new matrix so that no stored one has the name", () => {
    const row = (name: string): MatrixRow => ({ id: 1, name, spectral: false, outputs: [], detectors: 0, samples: [] });
    expect(freshName("spectral", [])).toBe("Unmixing");
    expect(freshName("compensation", [row("Compensation"), row("Compensation 2")])).toBe("Compensation 3");
  });
});

const matrix: MatrixSpec = {
  name: "Unmixing",
  spectral: true,
  detectors: ["B1-A", "B2-A", "B3-A"],
  outputs: [
    { detector: "B1-A", label: "FITC", name: "Comp-B1-A" },
    { detector: "B3-A", label: "AF 1", name: "Comp-B3-A" },
    { detector: "B2-A", label: "PE", name: "Comp-B2-A" },
  ],
  values: [1, 0.3, 0, 0.5, 0.6, 1, 0.1, 1, 0.4],
};

describe("signatures", () => {
  it("writes shares as percentages and detectors without their suffix", () => {
    expect(percent(1)).toBe("100");
    expect(percent(0.3528)).toBe("35.3");
    expect(percent(0.0003)).toBe("0");
    expect(percent(0.03)).toBe("3");
    expect(shortDetector("B5 (575)-A")).toBe("B5 (575)");
    expect(shortDetector("FSC-H")).toBe("FSC");
    expect(shortDetector("Time")).toBe("Time");
  });

  it("tells autofluorescence rows from stains", () => {
    expect(isGlow("AF 2")).toBe(true);
    expect(isGlow("Autofluorescence")).toBe(true);
    expect(isGlow("AF488")).toBe(false);
    expect(isGlow(null)).toBe(false);
  });

  it("draws a stored matrix's rows, stains in colour and autofluorescence in grey", () => {
    const spectra = matrixSpectra(matrix);
    expect(spectra.series.map((line) => [line.label, line.kind, line.tint, line.peak])).toEqual([
      ["FITC", "stain", 0, 0],
      ["AF 1", "glow", -1, null],
      ["PE", "stain", 1, 1],
    ]);
    expect(spectra.series[2]?.values).toEqual([0.1, 1, 0.4]);
    expect(rowTints(matrix, spectra)).toEqual([0, -1, 1]);
    expect(describeMatrix(matrix)).toBe("2 stains and 1 autofluorescence signature over 3 detectors");
  });

  it("draws a preview's controls in the colours of the control list", () => {
    const preview: CompPreview = {
      method: "spectral",
      detectors: [
        { name: "B1-A", stain: "FITC" },
        { name: "B2-A", stain: null },
      ],
      controls: [
        {
          sample: 7, name: "tube 1", outcome: "stain", stain: "FITC", detector: 0, reference: false, events: 10,
          gated: 9, positive: 4, negative: 5, separation: 50, signal: [1, 0.2], problem: null, notices: [],
        },
        {
          sample: 8, name: "tube 2", outcome: "failed", stain: null, detector: null, reference: false, events: 10,
          gated: 9, positive: null, negative: null, separation: null, signal: null, problem: "Too few events.", notices: [],
        },
        {
          sample: 9, name: "tube 3", outcome: "unstained", stain: null, detector: null, reference: true, events: 10,
          gated: 9, positive: null, negative: null, separation: null, signal: [0.4, 1], problem: null, notices: [],
        },
      ],
      autofluorescence: null,
      matrix: null,
      problem: null,
      notes: [],
    };
    const drafts: ControlDraft[] = [{ sample: 7, use: "stain", stain: "", detector: null, tint: 3 }];
    const plain = previewSpectra(preview, drafts);
    expect(plain.detectors).toEqual(["B1-A", "B2-A"]);
    expect(plain.series.map((line) => [line.label, line.kind, line.tint])).toEqual([
      ["FITC", "stain", 3],
      ["Unstained (tube 3)", "glow", -1],
    ]);
    // Once autofluorescence is found, its signatures stand in for the unstained control's own line.
    const found = previewSpectra(
      { ...preview, autofluorescence: { signatures: [{ label: "AF 1", signal: [0.5, 1], events: 9, brightness: 300 }], events: 9, explained: 0.9 } },
      drafts,
    );
    expect(found.series.map((line) => line.label)).toEqual(["FITC", "AF 1"]);
  });
});

describe("proposed controls", () => {
  const picked = withControls([], [1], samples);
  const pe = { sample: 1, use: "stain" as const, stain: "PE", name: "PE.fcs", well: "A01", why: "Well A01 in the control map M." };
  const blank = { sample: 4, use: "unstained" as const, name: "Blank beads.fcs", well: "A02", why: "Its name says it is unstained." };

  it("keeps what the person picked and replaces what an earlier proposal gave", () => {
    const first = withProposed(picked, [pe, blank]);
    expect(first.map((control) => [control.sample, control.stain, control.why])).toEqual([
      [1, "", undefined],
      [4, "", blank.why],
    ]);
    const second = withProposed(first, [{ ...pe, sample: 3, stain: "APC" }]);
    expect(second.map((control) => [control.sample, control.stain, control.tint])).toEqual([
      [1, "", 0],
      [3, "APC", 1],
    ]);
  });

  it("knows which controls were found in the cells with one color", () => {
    const found = [
      { ...pe, stain: "B2" },
      { ...pe, sample: 2, stain: "B2" },
      { ...pe, sample: 3, stain: "B5" },
      blank,
    ];
    const controls = withProposed([], found, true);
    expect(controls.map((control) => control.color)).toEqual(["B2", "B2", "B5", undefined]);
    // The person names one, and the other of its color can follow.
    const named = controls.map((control) => (control.sample === 1 ? { ...control, stain: "PE" } : control));
    expect(controls.map((control) => otherwiseNamed(controls, control).length)).toEqual([0, 0, 0, 0]);
    expect(named.map((control) => otherwiseNamed(named, control).map((row) => row.sample))).toEqual([[2], [1], [], []]);
    // Names and maps give real stain names, so nothing is offered there.
    expect(withProposed([], found).some((control) => control.color !== undefined)).toBe(false);
  });

  it("keeps only the wells of the plate in a control map", () => {
    const rows = samples.map((row) => (row.id === 2 ? row : { ...row, well: `A0${row.id}` }));
    const controls = withProposed(withControls([], [2, 3], rows), [pe, blank]);
    // 2 has no well and 3 is not among the samples.
    expect(mapEntries(controls, rows, new Set([1, 2, 4]))).toEqual({
      entries: [
        { well: "A01", use: "stain", stain: "PE" },
        { well: "A04", use: "unstained" },
      ],
      kept: [1, 4],
      left: 2,
    });
  });

  it("names a matrix after its plate", () => {
    expect(freshName("spectral", [], "P2")).toBe("Unmixing P2");
    expect(freshName("compensation", [], "")).toBe("Compensation");
  });
});

describe("the plate map", () => {
  it("is summed up per stain, with its most common texts first", () => {
    const one = (id: number, stain: string | null, says: string, elsewhere = false) => ({
      sample: id,
      use: stain === null ? ("unstained" as const) : ("stain" as const),
      ...(stain === null ? {} : { stain }),
      name: `${id}.fcs`,
      well: null,
      why: "",
      says,
      ...(elsewhere ? { elsewhere } : {}),
    });
    const taken = takenFromMap([
      one(1, null, "Unstained"),
      one(2, null, "Unstained", true),
      one(3, "PE", "Isotype-PE"),
      one(4, "PE", "CD3-PE"),
      one(5, "PE", "CD3-PE"),
    ]);
    expect(taken).toEqual([
      { stain: null, wells: 2, elsewhere: 1, says: [["Unstained", 2]] },
      { stain: "PE", wells: 3, elsewhere: 0, says: [["CD3-PE", 2], ["Isotype-PE", 1]] },
    ]);
  });
});
