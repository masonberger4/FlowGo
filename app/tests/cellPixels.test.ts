import { describe, expect, it } from "vitest";
import { decodeCell, decodeOutline, paintOutline, sharedRanges, toRgba, type CellImage } from "../src/ui/cells/cellPixels";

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

const image = (min: number, max: number): CellImage => ({
  width: 1,
  height: 2,
  channels: [{ name: "A", min, max }],
  pixels: [new Float32Array([min, max])],
});

describe("the outline of a cell", () => {
  it("is drawn on the cell's own rim only", () => {
    // A 4 by 4 image with a cell of 3 by 3 in its top left corner.
    const inside = new Uint8Array([1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 0, 0, 0, 0]);
    const rgba = new Uint8ClampedArray(16 * 4);
    paintOutline(rgba, inside, 4);
    const painted = [...inside.keys()].filter((at) => rgba[at * 4] === 255);
    expect(painted).toEqual([0, 1, 2, 4, 6, 8, 9, 10]);
  });

  it("is refused when it is something else or cut short", () => {
    const header = { kind: "outline", width: 2, height: 2, size: 1 };
    expect([...decodeOutline(encode(header, new Uint8Array([0, 1, 0, 0])))]).toEqual([0, 1, 0, 0]);
    expect(() => decodeOutline(encode(header, new Uint8Array([0])))).toThrow("ends early");
    expect(() => decodeOutline(encode({ ...header, kind: "cell" }, new Uint8Array(4)))).toThrow("did not send");
  });
});

describe("cell images", () => {
  it("decodes each channel of the frame", () => {
    const values = new Float32Array([1, 2, 3, 4, -1, -2, -3, -4]);
    const header = {
      kind: "cell",
      width: 2,
      height: 2,
      channels: [
        { name: "FSC", min: 1, max: 4 },
        { name: "SSC", min: -4, max: -1 },
      ],
    };
    const cell = decodeCell(encode(header, new Uint8Array(values.buffer)));
    expect(cell.channels.map((c) => c.name)).toEqual(["FSC", "SSC"]);
    expect([...(cell.pixels[1] ?? [])]).toEqual([-1, -2, -3, -4]);
  });

  it("refuses a frame that ends early", () => {
    const header = { kind: "cell", width: 2, height: 2, channels: [{ name: "FSC", min: 0, max: 1 }] };
    expect(() => decodeCell(encode(header, new Uint8Array(8)))).toThrow();
  });

  it("spreads a range over the grays", () => {
    const rgba = toRgba(new Float32Array([0, 0.5, 1, 2, -1, Number.NaN]), { low: 0, high: 1 });
    expect([0, 1, 2, 3, 4, 5].map((i) => rgba[i * 4])).toEqual([0, 128, 255, 255, 0, 0]);
    expect(rgba[3]).toBe(255);
    // Twice the gain makes the middle white.
    expect(toRgba(new Float32Array([0.5]), { low: 0, high: 1 }, 2)[0]).toBe(255);
    // No range: black.
    expect(toRgba(new Float32Array([0.5]), null)[0]).toBe(0);
  });

  it("covers every cell of a page with one range per channel", () => {
    expect(sharedRanges([image(0, 1), image(-0.5, 0.25)])).toEqual([{ low: -0.5, high: 1 }]);
    expect(sharedRanges([])).toEqual([]);
  });
});
