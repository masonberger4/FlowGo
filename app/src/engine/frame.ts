// A frame is how the engine sends numbers in bulk: a JSON header and raw
// data in one block of bytes. The layout is documented at
// crates/flowgo-app/src/plot.rs, `Frame::to_bytes`.

import type { GridHeader, HistogramHeader } from "./types";

export interface Frame<H = unknown> {
  header: H;
  /** The bytes after the header. They start at a multiple of 8. */
  data: ArrayBuffer;
}

const MAGIC = 0x31464746; // "FGF1", little-endian

export function decodeFrame<H = unknown>(bytes: ArrayBuffer): Frame<H> {
  if (bytes.byteLength < 8) throw new Error("The plot data is too short to be a frame.");
  const view = new DataView(bytes);
  if (view.getUint32(0, true) !== MAGIC) throw new Error("The plot data is not a FlowGo frame.");
  const headerLength = view.getUint32(4, true);
  const headerEnd = 8 + headerLength;
  if (headerEnd > bytes.byteLength) throw new Error("The plot data ends inside its header.");
  const header = JSON.parse(new TextDecoder().decode(new Uint8Array(bytes, 8, headerLength))) as H;
  const dataStart = Math.min(Math.ceil(headerEnd / 8) * 8, bytes.byteLength);
  return { header, data: bytes.slice(dataStart) };
}

export interface GridFrame {
  header: GridHeader;
  /** `bins[0] * bins[1]` counts, row by row, the row of the lowest y first. */
  counts: Uint32Array;
}

export interface HistogramFrame {
  header: HistogramHeader;
  /** `bins[0]` counts, from the start of the axis. */
  counts: Uint32Array;
}

export type PlotFrame = GridFrame | HistogramFrame;

/** Reads the answer of `plot.frame`: a grid for two parameters, a histogram for one. */
export function decodePlot(bytes: ArrayBuffer): PlotFrame {
  const { header, data } = decodeFrame<GridHeader | HistogramHeader>(bytes);
  if (header.kind !== "grid" && header.kind !== "histogram") {
    throw new Error(`Expected a plot, got ${String((header as { kind?: unknown }).kind)}.`);
  }
  const cells = header.bins.reduce((product, bins) => product * bins, 1);
  if (data.byteLength !== cells * 4) {
    throw new Error("The plot's counts do not match the size its header gives.");
  }
  // The engine writes little-endian, which is what every machine FlowGo
  // runs on uses, so the bytes can be viewed as they are.
  const counts = new Uint32Array(data, 0, cells);
  return header.kind === "grid" ? { header, counts } : { header, counts };
}
