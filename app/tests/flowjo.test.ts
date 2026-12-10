import { describe, expect, it } from "vitest";
import type { WspSampleRow } from "../src/engine/types";
import { baseName, importedRows } from "../src/state/flowjo";

describe("the FlowJo screen's helpers", () => {
  it("takes the file's name off a path with either kind of slash", () => {
    expect(baseName("C:\\Users\\me\\Plate 1\\Plate 1.wsp")).toBe("Plate 1.wsp");
    expect(baseName("/data/run/Plate 1.wsp")).toBe("Plate 1.wsp");
    expect(baseName("Plate 1.wsp")).toBe("Plate 1.wsp");
  });

  it("lines FlowGo's counts up with the populations that were imported", () => {
    const sample: WspSampleRow = {
      id: "1",
      name: "A01.fcs",
      events: 100,
      well: "A01",
      plate: null,
      link: "found",
      file: "/data/A01.fcs",
      recorded: "C:/gone/A01.fcs",
      populations: [
        { name: "Cells", depth: 0, kind: "polygon", count: 80 },
        { name: "Curly", depth: 1, kind: "other", count: 10, problem: "Left out: CurlyQuad gates are not read yet." },
        { name: "Low", depth: 1, kind: "range", count: 30 },
      ],
    };
    // The engine lists only what it imported, in the same order.
    expect(importedRows(sample).map((row) => row.name)).toEqual(["Cells", "Low"]);
  });
});
