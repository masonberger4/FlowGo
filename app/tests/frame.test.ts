import { describe, expect, it } from "vitest";
import { decodeFrame, decodePlot } from "../src/engine/frame";

/** Builds a frame the way the engine does (crates/flowgo-app/src/plot.rs). */
function encode(header: unknown, data: Uint8Array): ArrayBuffer {
  const json = new TextEncoder().encode(JSON.stringify(header));
  const start = Math.ceil((8 + json.length) / 8) * 8;
  const bytes = new Uint8Array(start + data.length);
  bytes.set([0x46, 0x47, 0x46, 0x31], 0); // "FGF1"
  new DataView(bytes.buffer).setUint32(4, json.length, true);
  bytes.set(json, 8);
  bytes.set(data, start);
  return bytes.buffer;
}

const axis = {
  index: 0,
  name: "FSC-A",
  scale: { type: "linear", min: 0, max: 100 },
  stored: false,
  min: 0,
  max: 100,
  ticks: [],
  curve: [0, 100],
};
const plot = { sample: 1, population: null, revision: 3, events: 4, shown: 4, peak: 4000000000, x: axis };

describe("frames", () => {
  it("decodes a header of any length and the data after it", () => {
    for (const header of [{}, { kind: "x" }, { kind: "density", note: "padding differs with length" }]) {
      const frame = decodeFrame(encode(header, new Uint8Array([1, 2, 3, 4])));
      expect(frame.header).toEqual(header);
      expect([...new Uint8Array(frame.data)]).toEqual([1, 2, 3, 4]);
    }
  });

  it("reads a grid and a histogram as little-endian counts", () => {
    const counts = new Uint32Array([0, 1, 70000, 4000000000]);
    const grid = decodePlot(encode({ ...plot, kind: "grid", bins: [2, 2], y: axis }, new Uint8Array(counts.buffer)));
    expect([...grid.counts]).toEqual([...counts]);
    expect(grid.header.x.name).toBe("FSC-A");
    const row = decodePlot(encode({ ...plot, kind: "histogram", bins: [4] }, new Uint8Array(counts.buffer)));
    expect(row.header.kind).toBe("histogram");
    expect([...row.counts]).toEqual([...counts]);
  });

  it("refuses bytes that are not a frame", () => {
    expect(() => decodeFrame(new ArrayBuffer(4))).toThrow(/too short/);
    expect(() => decodeFrame(new Uint8Array(16).buffer)).toThrow(/not a FlowGo frame/);
    const cut = encode({ kind: "density" }, new Uint8Array(0)).slice(0, 12);
    expect(() => decodeFrame(cut)).toThrow(/inside its header/);
  });

  it("refuses counts that do not match their header", () => {
    expect(() => decodePlot(encode({ ...plot, kind: "grid", bins: [2, 2], y: axis }, new Uint8Array(12)))).toThrow(
      /do not match/,
    );
    expect(() => decodePlot(encode({ ...plot, kind: "histogram", bins: [4] }, new Uint8Array(12)))).toThrow(
      /do not match/,
    );
    expect(() => decodePlot(encode({ kind: "table" }, new Uint8Array(0)))).toThrow(/Expected a plot/);
  });
});
