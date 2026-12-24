import { mkdirSync, writeFileSync } from "node:fs";
import { crc32 } from "node:zlib";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// The cell image gallery, against the real engine: a made-up sample with
// a folder of made-up per-event TIFFs, the way the A8 names them.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "cells");
const images = join(folder, "images");
const workspace = join(folder, "Cells test.flowgo");
const CHANNELS = ["LightLoss (Imaging)", "FSC", "SSC (Imaging)"];

async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

const ramp = (seed: number) => (at: number, x: number, y: number) => ((y * 8 + x + seed * 7 + at * 3) % 17) / 17;

/** A cell on a grainy background: round, or long in every fourth image. */
const cell = (seed: number) => (at: number, x: number, y: number) => {
  const long = seed % 4 === 0;
  const inside = ((x - 24) / (long ? 17 : 10)) ** 2 + ((y - 20) / (long ? 7 : 10)) ** 2 <= 1;
  return ((x * 7 + y * 13 + at + seed) % 11) / 1000 + (inside ? 0.5 + (seed % 5) / 10 : 0);
};

/** A little-endian TIFF with one page of 32-bit floats per channel. */
function tiff(seed: number, width = 8, height = 6, light: (at: number, x: number, y: number) => number = ramp(seed)): Buffer {
  const parts: Buffer[] = [];
  let length = 8;
  const header = Buffer.alloc(8);
  header.write("II*\0", 0, "latin1");
  parts.push(header);
  let link = 4;
  let linkPart = header;
  CHANNELS.forEach((name, at) => {
    const strip = length;
    const pixels = Buffer.alloc(width * height * 4);
    for (let i = 0; i < width * height; i++) pixels.writeFloatLE(light(at, i % width, Math.floor(i / width)), i * 4);
    let text = Buffer.from(`${name}\0`, "latin1");
    if (text.length % 2 === 1) text = Buffer.concat([text, Buffer.alloc(1)]);
    const textAt = strip + pixels.length;
    const ifd = textAt + text.length;
    linkPart.writeUInt32LE(ifd, link);
    const tags: [number, number, number, number][] = [
      [256, 4, 1, width],
      [257, 4, 1, height],
      [258, 3, 1, 32],
      [259, 3, 1, 1],
      [262, 3, 1, 1],
      [273, 4, 1, strip],
      [277, 3, 1, 1],
      [278, 4, 1, height],
      [279, 4, 1, pixels.length],
      // Four bytes or fewer are held in the entry itself.
      [285, 2, name.length + 1, name.length + 1 <= 4 ? text.readUInt32LE(0) : textAt],
      [339, 3, 1, 3],
    ];
    const directory = Buffer.alloc(2 + tags.length * 12 + 4);
    directory.writeUInt16LE(tags.length, 0);
    tags.forEach(([tag, kind, count, value], index) => {
      const at = 2 + index * 12;
      directory.writeUInt16LE(tag, at);
      directory.writeUInt16LE(kind, at + 2);
      directory.writeUInt32LE(count, at + 4);
      directory.writeUInt32LE(value, at + 8);
    });
    parts.push(pixels, text, directory);
    length = ifd + directory.length;
    linkPart = directory;
    link = directory.length - 4;
  });
  return Buffer.concat(parts);
}

/** A zip archive of the files, stored without compression. */
function zip(files: { name: string; bytes: Buffer }[]): Buffer {
  const parts: Buffer[] = [];
  const directory: Buffer[] = [];
  let offset = 0;
  for (const { name, bytes } of files) {
    const path = Buffer.from(name, "latin1");
    // The fields a file's own header and its directory entry share.
    const shared = Buffer.alloc(26);
    shared.writeUInt16LE(20, 0);
    shared.writeUInt32LE(crc32(bytes), 10);
    shared.writeUInt32LE(bytes.length, 14);
    shared.writeUInt32LE(bytes.length, 18);
    shared.writeUInt16LE(path.length, 22);
    parts.push(Buffer.from("PK\x03\x04", "latin1"), shared, path, bytes);
    const rest = Buffer.alloc(14);
    rest.writeUInt32LE(offset, 10);
    directory.push(Buffer.from("PK\x01\x02\x14\0", "latin1"), shared, rest, path);
    offset += 30 + path.length + bytes.length;
  }
  const listed = Buffer.concat(directory);
  const end = Buffer.alloc(22);
  end.write("PK\x05\x06", 0, "latin1");
  end.writeUInt16LE(files.length, 8);
  end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(listed.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...parts, listed, end]);
}

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("the cell images of a population are shown page by page", async ({ page }) => {
  mkdirSync(images, { recursive: true });
  writeSyntheticFcs(join(folder, "A01-Sample_001.fcs"), 2000, 5);
  // Images for the first 30 events, numbered from 1 as the A8 is assumed to.
  for (let row = 0; row < 30; row++) {
    writeFileSync(join(images, `Sample_001_${String(row + 1).padStart(8, "0")}.tiff`), tiff(row));
  }
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [join(folder, "A01-Sample_001.fcs")] });
  await page.goto("/");
  await page.getByRole("option", { name: /A01-Sample_001/ }).click();
  await expect(page.getByRole("tree")).toHaveAttribute("aria-busy", "false");

  await page.getByRole("treeitem").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Analyze" }).click();
  await page.getByRole("menuitem", { name: "Cell images…" }).click();

  const sheet = page.getByRole("dialog", { name: "Cell images" });
  await expect(sheet).toBeVisible();
  page.once("dialog", (dialog) => void dialog.accept(images));
  await sheet.getByRole("button", { name: "Choose a folder…" }).click();
  await expect(sheet.locator(".cells-count")).toHaveText("Cells 1 to 24 of 30");
  await expect(sheet.locator(".cell-card")).toHaveCount(24);
  await expect(sheet.locator(".cell-channel")).toHaveCount(24 * 3);
  await expect(sheet.locator(".cell-card figcaption").first()).toHaveText("Event 1");
  // Nothing in the folder says where numbering starts, so 1 is assumed and said.
  await expect(sheet.getByText(/so 1 is assumed/)).toBeVisible();

  // A channel can be hidden.
  await sheet.getByRole("checkbox", { name: "FSC" }).uncheck();
  await expect(sheet.locator(".cell-channel")).toHaveCount(24 * 2);

  await sheet.getByRole("button", { name: "Next" }).click();
  await expect(sheet.locator(".cells-count")).toHaveText("Cells 25 to 30 of 30");
  await expect(sheet.locator(".cell-card")).toHaveCount(6);
  await expect(sheet.locator(".cell-card figcaption").first()).toHaveText("Event 25");

  // The same images still in a zip file, laid out the way the extractor does.
  const zipped = join(folder, "images.zip");
  const packed = Array.from({ length: 12 }, (_, row) => ({
    name: `Sample_001/00000000/Sample_001_${String(row + 1).padStart(8, "0")}.tiff`,
    bytes: tiff(row),
  }));
  writeFileSync(zipped, zip(packed));
  page.once("dialog", (dialog) => void dialog.accept(zipped));
  await sheet.getByRole("button", { name: "Change zip file…" }).click();
  await expect(sheet.locator(".cells-count")).toHaveText("Cells 1 to 12 of 12");
  await expect(sheet.locator(".cell-channel")).toHaveCount(12 * 2);
  await expect(sheet.locator(".cells-folder")).toHaveText(zipped);
  await expect(sheet.locator(".cells-problem")).toHaveCount(0);

  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
});

test("the cells are measured from their images", async ({ page }) => {
  const home = join(scratch, "cells-measured");
  const pictures = join(home, "images");
  mkdirSync(pictures, { recursive: true });
  writeSyntheticFcs(join(home, "A01-Sample_001.fcs"), 2000, 5);
  for (let row = 0; row < 40; row++) {
    writeFileSync(join(pictures, `Sample_001_${String(row + 1).padStart(8, "0")}.tiff`), tiff(row, 48, 40, cell(row)));
  }
  await engine(page, "workspace.create", { path: join(home, "Measured.flowgo") });
  const { added } = await engine<{ added: number[] }>(page, "samples.add", { paths: [join(home, "A01-Sample_001.fcs")] });
  await page.goto("/");
  await page.getByRole("option", { name: /A01-Sample_001/ }).click();
  await expect(page.getByRole("tree")).toHaveAttribute("aria-busy", "false");
  await page.getByRole("treeitem").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Analyze" }).click();
  await page.getByRole("menuitem", { name: "Cell images…" }).click();
  const sheet = page.getByRole("dialog", { name: "Cell images" });
  page.once("dialog", (dialog) => void dialog.accept(pictures));
  await sheet.getByRole("button", { name: "Choose a folder…" }).click();
  await expect(sheet.locator(".cells-count")).toHaveText("Cells 1 to 24 of 40");

  await sheet.getByRole("button", { name: "Measure…" }).click();
  const panel = sheet.getByRole("region", { name: "Measure cells" });
  // Nothing in this file shows what the images show, so the person decides.
  await expect(panel.getByText(/cannot tell which event each image belongs to/)).toBeVisible();
  const measure = panel.getByRole("button", { name: "Measure cells" });
  await expect(measure).toBeDisabled();
  await sheet.getByLabel("Image numbers start at").selectOption("1");
  await expect(panel.getByText(/Image numbers start at 1/)).toBeVisible();
  await expect(panel.getByLabel("Outline cells in")).toHaveValue("SSC (Imaging)");

  // The outline is drawn on the images in yellow.
  const yellow = () =>
    sheet
      .locator("canvas.cell-channel")
      .first()
      .evaluate((canvas: HTMLCanvasElement) => {
        const { data } = canvas.getContext("2d")?.getImageData(0, 0, canvas.width, canvas.height) ?? { data: [] };
        let count = 0;
        for (let i = 0; i < data.length; i += 4) if (data[i] === 255 && data[i + 1] === 204 && data[i + 2] === 0) count++;
        return count;
      });
  await expect.poll(yellow).toBeGreaterThan(30);

  await panel.getByRole("checkbox", { name: "Radial Moment" }).uncheck();
  await measure.click();
  await expect(panel.getByText(/^40 cells measured\. /)).toBeVisible();
  const names = (await engine<{ name: string }[]>(page, "scales.list", { sample: added[0] })).map((row) => row.name);
  expect(names).toContain("Image Size");
  expect(names).toContain("Image Eccentricity (SSC)");
  expect(names.filter((name) => name.includes("Radial Moment"))).toEqual([]);

  const runs = panel.getByRole("list", { name: "Measurements of this sample" });
  await expect(runs.getByRole("listitem")).toHaveCount(1);
  if (process.env.FLOWGO_SHOTS) await page.screenshot({ path: join(process.env.FLOWGO_SHOTS, "measure.png") });
  await runs.getByRole("button", { name: "Remove" }).click();
  await expect(runs).toHaveCount(0);
  const after = await engine<{ name: string }[]>(page, "scales.list", { sample: added[0] });
  expect(after.some((row) => row.name.startsWith("Image "))).toBe(false);
});
