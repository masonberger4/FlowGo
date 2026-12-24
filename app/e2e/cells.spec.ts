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

/** A little-endian TIFF with one 8 by 6 page of 32-bit floats per channel. */
function tiff(seed: number): Buffer {
  const width = 8;
  const height = 6;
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
    for (let i = 0; i < width * height; i++) pixels.writeFloatLE(((i + seed * 7 + at * 3) % 17) / 17, i * 4);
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
