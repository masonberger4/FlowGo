// Writes made-up FCS files for the browser tests: a few clouds of events
// that look enough like blood cells for plots and gates to have something
// to show. Nothing here comes from anyone's data.

import { writeFileSync } from "node:fs";

/** A small repeatable random number generator (mulberry32). */
function random(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export const PARAMETERS = [
  { name: "FSC-A", label: "" },
  { name: "SSC-A", label: "" },
  { name: "FSC-H", label: "" },
  { name: "B530-A", label: "CD3 FITC" },
  { name: "R670-A", label: "CD4 APC" },
  { name: "V450-A", label: "CD8 BV421" },
] as const;

const RANGE = 262144;

/**
 * Writes an FCS 3.1 file of `events` events, 32-bit floats, to `path`. In
 * `offScale` of them B530-A is at the top of its range.
 */
export function writeSyntheticFcs(path: string, events: number, seed = 7, offScale = 0): void {
  const next = random(seed);
  const normal = (mean: number, spread: number): number => {
    const u = Math.max(next(), 1e-12);
    return mean + spread * Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * next());
  };
  const stain = (positive: boolean, decade: number): number =>
    positive ? 10 ** normal(decade, 0.22) : normal(60, 140);
  const within = (value: number): number => Math.min(RANGE - 1, value);

  const columns = PARAMETERS.length;
  const data = new Float32Array(events * columns);
  for (let event = 0; event < events; event++) {
    const kind = next();
    let forward: number;
    let side: number;
    let cd3 = false;
    let cd4 = false;
    let cd8 = false;
    if (kind < 0.55) {
      // Lymphocytes: small, smooth, and the ones that carry the stains.
      forward = normal(62000, 9000);
      side = normal(30000, 7000);
      cd3 = next() < 0.62;
      cd4 = cd3 && next() < 0.6;
      cd8 = cd3 && !cd4 && next() < 0.85;
    } else if (kind < 0.8) {
      forward = normal(112000, 15000);
      side = normal(82000, 16000);
    } else {
      forward = Math.abs(normal(14000, 9000));
      side = Math.abs(normal(11000, 8000));
    }
    const at = event * columns;
    data[at] = within(Math.max(0, forward));
    data[at + 1] = within(Math.max(0, side));
    data[at + 2] = within(Math.max(0, forward * normal(0.82, 0.03)));
    data[at + 3] = within(stain(cd3, 3.9));
    if (offScale > 0 && next() < offScale) data[at + 3] = RANGE - 1;
    data[at + 4] = within(stain(cd4, 4.1));
    data[at + 5] = within(stain(cd8, 3.8));
  }

  const dataStart = 4096;
  const dataEnd = dataStart + data.byteLength - 1;
  const pairs: [string, string][] = [
    ["$BEGINANALYSIS", "0"],
    ["$ENDANALYSIS", "0"],
    ["$BEGINSTEXT", "0"],
    ["$ENDSTEXT", "0"],
    ["$BEGINDATA", String(dataStart)],
    ["$ENDDATA", String(dataEnd)],
    ["$BYTEORD", "1,2,3,4"],
    ["$DATATYPE", "F"],
    ["$MODE", "L"],
    ["$NEXTDATA", "0"],
    ["$PAR", String(columns)],
    ["$TOT", String(events)],
    ["$CYT", "FlowGo test file"],
  ];
  PARAMETERS.forEach((parameter, index) => {
    const n = index + 1;
    pairs.push([`$P${n}N`, parameter.name], [`$P${n}B`, "32"], [`$P${n}E`, "0,0"], [`$P${n}R`, String(RANGE)]);
    if (parameter.label !== "") pairs.push([`$P${n}S`, parameter.label]);
  });
  const text = `|${pairs.map(([key, value]) => `${key}|${value}`).join("|")}|`;
  const textStart = 256;
  const textEnd = textStart + text.length - 1;
  if (textEnd >= dataStart) throw new Error("The text of the test file does not fit before its data.");
  const offset = (value: number) => String(value).padStart(8, " ");
  const head = `FCS3.1    ${offset(textStart)}${offset(textEnd)}${offset(dataStart)}${offset(dataEnd)}${offset(0)}${offset(0)}`;

  const file = Buffer.alloc(dataStart + data.byteLength, 0x20);
  file.write(head, 0, "latin1");
  file.write(text, textStart, "latin1");
  // The numbers go in as they are in memory, which is little-endian wherever the tests run.
  Buffer.from(data.buffer, data.byteOffset, data.byteLength).copy(file, dataStart);
  writeFileSync(path, file);
}
