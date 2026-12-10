import { describe, expect, it } from "vitest";
import { decodeDensity, decodeFrame } from "../src/engine/frame";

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

const axis = { name: "FSC-A", scale: "linear", min: 0, max: 100, ticks: [] };

describe("frames", () => {
  it("decodes a header of any length and the data after it", () => {
    for (const header of [{}, { kind: "x" }, { kind: "density", note: "padding differs with length" }]) {
      const frame = decodeFrame(encode(header, new Uint8Array([1, 2, 3, 4])));
      expect(frame.header).toEqual(header);
      expect([...new Uint8Array(frame.data)]).toEqual([1, 2, 3, 4]);
    }
  });

  it("reads a density grid as little-endian counts", () => {
    const counts = new Uint32Array([0, 1, 70000, 4000000000]);
    const header = { kind: "density", bins: [2, 2], events: 4, shown: 4, clipped: 0, peak: 4000000000, x: axis, y: axis };
    const frame = decodeDensity(encode(header, new Uint8Array(counts.buffer)));
    expect([...frame.counts]).toEqual([...counts]);
    expect(frame.header.x.name).toBe("FSC-A");
  });

  it("refuses bytes that are not a frame", () => {
    expect(() => decodeFrame(new ArrayBuffer(4))).toThrow(/too short/);
    expect(() => decodeFrame(new Uint8Array(16).buffer)).toThrow(/not a FlowGo frame/);
    const cut = encode({ kind: "density" }, new Uint8Array(0)).slice(0, 12);
    expect(() => decodeFrame(cut)).toThrow(/inside its header/);
  });

  it("refuses a grid that does not match its header", () => {
    const header = { kind: "density", bins: [2, 2], events: 0, shown: 0, clipped: 0, peak: 0, x: axis, y: axis };
    expect(() => decodeDensity(encode(header, new Uint8Array(12)))).toThrow(/does not match/);
    expect(() => decodeDensity(encode({ kind: "histogram" }, new Uint8Array(0)))).toThrow(/density/);
  });
});
