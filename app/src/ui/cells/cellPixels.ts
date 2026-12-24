// Turning a cell image's channels (32-bit floats from `images.read`) into
// gray pixels for a canvas.

import { decodeFrame } from "../../engine/frame";

export interface CellChannelHeader {
  name: string;
  /** The smallest and largest finite value, or null when none is finite. */
  min: number | null;
  max: number | null;
}

export interface CellHeader {
  kind: "cell";
  width: number;
  height: number;
  channels: CellChannelHeader[];
}

export interface CellImage {
  width: number;
  height: number;
  channels: CellChannelHeader[];
  /** One array of `width * height` values per channel, top row first. */
  pixels: Float32Array[];
}

/** A display range: values at or below `low` are black, at or above `high` white. */
export interface Range {
  low: number;
  high: number;
}

/** Decodes the frame `images.read` sends. */
export function decodeCell(bytes: ArrayBuffer): CellImage {
  const frame = decodeFrame<CellHeader>(bytes);
  const { width, height, channels } = frame.header;
  if (frame.header.kind !== "cell") throw new Error("The engine did not send a cell image.");
  const size = width * height;
  if (frame.data.byteLength < size * channels.length * 4) throw new Error("The cell image ends early.");
  const pixels = channels.map((_, at) => new Float32Array(frame.data, at * size * 4, size));
  return { width, height, channels, pixels };
}

/** What `images.outline` sends: 1 for every pixel inside the cell. */
export function decodeOutline(bytes: ArrayBuffer): Uint8Array {
  const frame = decodeFrame<{ kind: string; width: number; height: number }>(bytes);
  if (frame.header.kind !== "outline") throw new Error("The engine did not send an outline.");
  const size = frame.header.width * frame.header.height;
  if (frame.data.byteLength < size) throw new Error("The outline ends early.");
  return new Uint8Array(frame.data, 0, size);
}

/** Draws the rim of the cell in yellow: its pixels that touch one outside. */
export function paintOutline(rgba: Uint8ClampedArray, inside: Uint8Array, width: number): void {
  const height = inside.length / width;
  const out = (x: number, y: number) => x < 0 || y < 0 || x >= width || y >= height || inside[y * width + x] !== 1;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      if (out(x, y) || !(out(x - 1, y) || out(x + 1, y) || out(x, y - 1) || out(x, y + 1))) continue;
      rgba.set([255, 204, 0, 255], (y * width + x) * 4);
    }
  }
}

/** The channel's own range, or null when it has no finite value. */
export function ownRange(channel: CellChannelHeader): Range | null {
  return channel.min === null || channel.max === null ? null : { low: channel.min, high: channel.max };
}

/**
 * One range per channel that covers every image given, so the cells of a
 * page can be compared by brightness.
 */
export function sharedRanges(images: CellImage[]): (Range | null)[] {
  const count = Math.max(0, ...images.map((image) => image.channels.length));
  const ranges: (Range | null)[] = [];
  for (let at = 0; at < count; at++) {
    let range: Range | null = null;
    for (const image of images) {
      const channel = image.channels[at];
      const own = channel ? ownRange(channel) : null;
      if (own === null) continue;
      range = range === null ? { ...own } : { low: Math.min(range.low, own.low), high: Math.max(range.high, own.high) };
    }
    ranges.push(range);
  }
  return ranges;
}

/**
 * Gray RGBA pixels for an ImageData. `gain` above 1 brightens: the top of
 * the range is lowered to `low + (high - low) / gain`. NaN, and every value
 * when the range is empty, is black.
 */
export function toRgba(values: Float32Array, range: Range | null, gain = 1): Uint8ClampedArray<ArrayBuffer> {
  const out = new Uint8ClampedArray(new ArrayBuffer(values.length * 4));
  const span = range === null ? 0 : (range.high - range.low) / Math.max(gain, 1e-6);
  const low = range?.low ?? 0;
  for (let i = 0; i < values.length; i++) {
    const v = values[i] ?? Number.NaN;
    const gray = span > 0 && Number.isFinite(span) && !Number.isNaN(v) ? Math.round(Math.min(Math.max((v - low) / span, 0), 1) * 255) : 0;
    out[i * 4] = gray;
    out[i * 4 + 1] = gray;
    out[i * 4 + 2] = gray;
    out[i * 4 + 3] = 255;
  }
  return out;
}
