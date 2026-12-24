import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

// The qFACS screen against the real engine, on a made-up plate: a bead tube of four
// Quantibrite levels and one plate of titrations whose PE follows a known binding curve,
// so the screen must find the antigens per cell the files were made with.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "qfacs");
const workspace = join(folder, "qFACS test.flowgo");

/** PE molecules per bead of the made-up lot, Low to High. */
const LOT = [474, 5359, 23843, 62336];
/** gMFI = GAIN × PE molecules: the made-up cytometer's bead curve. */
const GAIN = 0.8;
const AF = 300;
const KD = 0.5;
const NS = 200;
const BMAX: Record<string, number> = { "Line 1": 50000, "Line 2": 12000 };

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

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

/** Writes an FCS 3.1 file of FSC-A and PE-A, 32-bit floats; `pe` gives each event's PE. */
function writeFcs(
  path: string,
  events: number,
  seed: number,
  pe: (normal: () => number, next: () => number) => number,
): void {
  const next = random(seed);
  const normal = () => Math.sqrt(-2 * Math.log(Math.max(next(), 1e-12))) * Math.cos(2 * Math.PI * next());
  const data = new Float32Array(events * 2);
  for (let event = 0; event < events; event++) {
    // One event in ten is debris, below the live gate.
    const debris = next() < 0.1;
    data[event * 2] = Math.max(0, debris ? 8000 + 3000 * normal() : 70000 + 8000 * normal());
    data[event * 2 + 1] = Math.min(262143, pe(normal, next));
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
    ["$PAR", "2"],
    ["$TOT", String(events)],
    ["$CYT", "FlowGo test file"],
    ["$P1N", "FSC-A"],
    ["$P1B", "32"],
    ["$P1E", "0,0"],
    ["$P1R", "262144"],
    ["$P2N", "PE-A"],
    ["$P2B", "32"],
    ["$P2E", "0,0"],
    ["$P2R", "262144"],
  ];
  const text = `|${pairs.map(([key, value]) => `${key}|${value}`).join("|")}|`;
  const offset = (value: number) => String(value).padStart(8, " ");
  const head = `FCS3.1    ${offset(256)}${offset(256 + text.length - 1)}${offset(dataStart)}${offset(dataEnd)}${offset(0)}${offset(0)}`;
  const file = Buffer.alloc(dataStart + data.byteLength, 0x20);
  file.write(head, 0, "latin1");
  file.write(text, 256, "latin1");
  Buffer.from(data.buffer, data.byteOffset, data.byteLength).copy(file, dataStart);
  writeFileSync(path, file);
}

/** The plate: Line 1 with the antibody (A) and its isotype (B), Line 2 with the antibody only (C). */
const LAYOUT = [
  { row: "A", cell_line: "Line 1", reagent: "Ab X" },
  { row: "B", cell_line: "Line 1", reagent: "Iso" },
  { row: "C", cell_line: "Line 2", reagent: "Ab X" },
].map((line) => ({
  plate_id: "P1",
  ...line,
  top_conc_ug_ml: 10,
  dilution_factor: 3,
  first_col: 1,
  n_points: 8,
  blank_cols: [12],
}));

function makeFiles(): string[] {
  mkdirSync(folder, { recursive: true });
  const paths: string[] = [];
  const beads = join(folder, "Beads.fcs");
  // A quarter of the beads at each level, a little spread.
  writeFcs(beads, 8000, 99, (normal, next) => {
    const level = LOT[Math.floor(next() * 4)] as number;
    return GAIN * level * 10 ** (0.03 * normal());
  });
  paths.push(beads);
  let seed = 1;
  for (const line of LAYOUT) {
    for (const col of [1, 2, 3, 4, 5, 6, 7, 8, 12]) {
      const blank = col === 12;
      const conc = blank ? 0 : 10 / 3 ** (col - 1);
      const specific = line.reagent === "Ab X" ? ((BMAX[line.cell_line] ?? 0) * conc) / (KD + conc) : 0;
      const molecules = AF + specific + NS * conc;
      const name = `${line.row}${String(col).padStart(2, "0")}-${line.cell_line.replace(" ", "")}.fcs`;
      const path = join(folder, name);
      writeFcs(path, 3000, seed++, (normal) => GAIN * molecules * 10 ** (0.15 * normal()));
      paths.push(path);
    }
  }
  return paths;
}

const config = {
  setup: {
    experiment: { experiment_id: "Made-up plate", pe_parameter: "PE-A", live_gate: "Live" },
    beads: [{ bead_run: "Set 1", kit_lot: "TEST", pe: LOT }],
    reagents: [
      { name: "Ab X", target: "Antigen X", is_isotype: false, fp_ratio: 1, valency: 1, matched_isotype: "Iso" },
      { name: "Iso", is_isotype: true, fp_ratio: 1 },
    ],
    cell_lines: [{ cell_line: "Line 1" }, { cell_line: "Line 2" }],
    plates: [{ plate_id: "P1", bead_run: "Set 1" }],
    layout: LAYOUT,
  },
  source: "made-up setup.xlsx",
};

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("the qFACS screen finds the antigens per cell the plate was made with", async ({ page }) => {
  test.setTimeout(120_000);
  const paths = makeFiles();
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths });
  const samples = await engine<{ id: number; name: string }[]>(page, "samples.list");
  const beads = samples.find((s) => s.name === "Beads.fcs")?.id as number;
  const first = samples.find((s) => s.name.startsWith("A01"))?.id as number;
  await engine(page, "gates.add", { sample: first, name: "Live", gate: { type: "range", x: 0, range: { min: 30000 } } });
  await engine(page, "gates.copy", {
    from: first,
    to: samples.filter((s) => s.id !== first && s.id !== beads).map((s) => s.id),
  });
  await engine(page, "qfacs.set", { config });
  await page.goto("/");

  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "qFACS", exact: true }).click();
  await expect(page.getByRole("heading", { name: "qFACS: antigens per cell" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Made-up plate" })).toBeVisible();
  await expect(page.getByRole("gridcell")).toHaveCount(96);
  await expect(page.getByLabel("Live gate")).toHaveValue("Live");
  await expect(page.getByLabel("PE parameter")).toHaveValue("PE-A");

  // FlowGo finds the four peaks of the bead tube, the only sample with bead in its name. The
  // made-up files have no side scatter, so it says that debris was not taken out.
  await page.getByRole("button", { name: "Gate the four peaks" }).click();
  const toast = page.getByText("Gated the four bead peaks of Beads.fcs. Look at them before you use them");
  await expect(toast).toBeVisible();
  await expect(page.getByLabel("Bead sample")).toHaveValue(String(beads));
  if (process.env.FLOWGO_SCREENSHOTS) {
    await page.screenshot({ path: join(process.env.FLOWGO_SCREENSHOTS, "qfacs-bead-peaks.png") });
  }
  const tree = await engine<{ populations: { name: string; auto?: unknown }[] }>(page, "gates.tree", { sample: beads });
  expect(tree.populations.map((population) => population.name)).toEqual(["Low", "Med Low", "Med High", "High"]);
  // It leaves gates that are there as they are.
  await page.getByRole("button", { name: "Gate the four peaks" }).click();
  await expect(page.getByText("already has a population named Low", { exact: false })).toBeVisible();
  for (const message of [page.getByRole("status"), page.getByRole("alert")]) {
    await message.getByRole("button", { name: "Dismiss" }).click();
  }

  await page.getByRole("button", { name: "Run", exact: true }).click();
  const results = page.getByRole("region", { name: "qFACS results" });
  await expect(results.getByText("PASS")).toBeVisible();
  await expect(results.getByText("Beads.fcs", { exact: false })).toBeVisible();
  const tables = results.locator(".qfacs-table.antigens");
  await expect(tables).toHaveCount(2);
  const value = async (table: number, line: string) => {
    const text = await tables.nth(table).getByRole("row", { name: new RegExp(`^${line}`) }).locator(".qfacs-value").innerText();
    return Number(text.replace(/,/g, ""));
  };
  // Isotype subtracted: the Bmax the files were made with, within the noise of 3,000 events.
  const line1 = await value(0, "Line 1");
  expect(Math.abs(line1 / 50000 - 1)).toBeLessThan(0.05);
  // The NS fit finds it too, and Line 2 has no isotype, so the NS fit only.
  expect(Math.abs((await value(1, "Line 1")) / 50000 - 1)).toBeLessThan(0.05);
  expect(Math.abs((await value(1, "Line 2")) / 12000 - 1)).toBeLessThan(0.08);
  await expect(tables.nth(0).getByText("no isotype: see NS fit")).toBeVisible();
  await expect(results.locator(".qfacs-curve-pair")).toHaveCount(2);
  await expect(page.locator(".qfacs-well.missing")).toHaveCount(0);

  // Numbers open to their math: antigens, the fit's Bmax, a well, and the bead line it was read from.
  const math = page.getByRole("dialog", { name: "The math" });
  await tables.nth(0).getByRole("row", { name: /^Line 1/ }).locator(".qfacs-value").getByRole("button").click();
  await expect(math.getByRole("heading", { name: "Antigens per cell" })).toBeVisible();
  await expect(math.locator(".math-steps li").last()).toContainText(String(line1));
  await math.locator(".math-inputs").getByRole("button").click();
  await expect(math.getByRole("heading", { name: "Bmax", exact: true })).toBeVisible();
  const points = math.getByRole("table", { name: "The products that are added up" });
  await expect(points.locator("tbody tr")).toHaveCount(8);
  if (process.env.FLOWGO_SCREENSHOTS) {
    await page.screenshot({ path: join(process.env.FLOWGO_SCREENSHOTS, "qfacs-math-bmax.png") });
  }
  await points.getByRole("button", { name: "A01" }).click();
  await expect(math.getByRole("heading", { name: "Antibodies bound per cell, less the isotype's" })).toBeVisible();
  await expect(math.getByRole("table", { name: "Wells of Iso" }).locator("tbody tr")).toHaveCount(8);
  if (process.env.FLOWGO_SCREENSHOTS) {
    await page.screenshot({ path: join(process.env.FLOWGO_SCREENSHOTS, "qfacs-math-well.png") });
  }
  await math.locator(".math-inputs").getByRole("button").nth(1).click();
  await expect(math.getByRole("heading", { name: "Slope of the bead line" })).toBeVisible();
  await math.getByRole("table", { name: "The four beads" }).getByRole("button", { name: "High", exact: true }).click();
  await expect(math.getByRole("heading", { name: /^Geometric mean of PE-A/ })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(math).toBeHidden();
  await page.getByRole("button", { name: "See the math of C12" }).click();
  await expect(math.getByRole("heading", { name: "PE molecules per cell" })).toBeVisible();
  await page.keyboard.press("Escape");
  await results.locator(".qfacs-curve-pair").first().locator("figcaption").first().getByRole("button").first().click();
  await expect(math.getByRole("heading", { name: "Kd, µg/mL" })).toBeVisible();
  await expect(math.getByRole("table", { name: "Other Kds" }).locator("tbody tr")).toHaveCount(5);
  await page.keyboard.press("Escape");
  await expect(math).toBeHidden();

  // A QC limit is one step of undo, and the run follows it.
  const events = page.getByLabel("Min live events");
  await events.fill("5000");
  await events.press("Enter");
  // Every well now has too few live events.
  await expect(page.locator(".qfacs-well.flagged")).toHaveCount(27);
  const undo = page.getByRole("button", { name: "Undo", exact: true });
  await expect(undo).toHaveAttribute("title", /Change the qFACS QC limits/);
  await undo.click();
  await expect(events).toHaveValue("");
  await expect(page.locator(".qfacs-well.flagged")).not.toHaveCount(27);

  // A blank setup workbook to fill in.
  const blank = join(folder, "blank setup.xlsx");
  page.once("dialog", (dialog) => void dialog.accept(blank));
  await page.getByRole("button", { name: "Blank workbook…" }).click();
  await expect(page.getByText("Saved a blank setup workbook")).toBeVisible();
  expect(existsSync(blank)).toBe(true);
  await page.getByRole("button", { name: "Dismiss" }).click();

  // The results workbook.
  const out = join(folder, "results.xlsx");
  page.once("dialog", (dialog) => void dialog.accept(out));
  await page.getByRole("button", { name: "Export results…" }).click();
  await expect(page.getByText("Exported the qFACS results")).toBeVisible();
  expect(existsSync(out)).toBe(true);
  await page.getByRole("button", { name: "Dismiss" }).click();

  if (process.env.FLOWGO_SCREENSHOTS) {
    await page.setViewportSize({ width: 1600, height: 1000 });
    await page.getByRole("button", { name: "Run again" }).click();
    await expect(page.getByRole("button", { name: "Run again" })).toBeEnabled();
    await page.screenshot({ path: join(process.env.FLOWGO_SCREENSHOTS, "qfacs-screen.png") });
  }
  await engine(page, "workspace.close");
});
