import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

// The LEGENDplex screen against the real engine, on a made-up plate: two bead sets, three
// bead IDs, and a reporter that follows a known 4PL curve of each analyte's concentration,
// so the screen must find the concentrations the files were made with.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "legendplex");
const workspace = join(folder, "LEGENDplex test.flowgo");

/** The kit: name, set, bead ID, log10 FSC, log10 SSC, log10 classification, EC50. */
const BEADS = [
  { name: "IL-6", set: "A", id: 4, fsc: 4.3, ssc: 3.7, apc: 2.5, ec50: 800 },
  { name: "TNF", set: "A", id: 5, fsc: 4.3, ssc: 3.7, apc: 3.6, ec50: 2500 },
  { name: "IFN-g", set: "B", id: 3, fsc: 4.7, ssc: 4.2, apc: 3.0, ec50: 1500 },
] as const;
const TOP = 10000;
/** Samples in C1 to C3, diluted 2-fold: the concentration of each analyte in the sample. */
const SAMPLES: [string, string, number[]][] = [
  ["C1", "Donor 1", [500, 2000, 100]],
  ["C2", "Donor 2", [3000, 400, 1200]],
  ["C3", "Donor 3", [150, 6000, 4000]],
];

const mfi = (conc: number, ec50: number) => 40000 + (30 - 40000) / (1 + (conc / ec50) ** 1.3);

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

/** Writes an FCS 3.1 file of FSC-A, SSC-A, APC-A and PE-A, 32-bit floats, 300 events per bead. */
function writeWell(path: string, well: string, conc: number[], seed: number): void {
  const next = random(seed);
  const normal = () => Math.sqrt(-2 * Math.log(Math.max(next(), 1e-12))) * Math.cos(2 * Math.PI * next());
  const per = 300;
  const data = new Float32Array(BEADS.length * per * 4);
  let at = 0;
  BEADS.forEach((bead, k) => {
    for (let e = 0; e < per; e++) {
      data[at++] = 10 ** (bead.fsc + 0.03 * normal());
      data[at++] = 10 ** (bead.ssc + 0.03 * normal());
      data[at++] = 10 ** (bead.apc + 0.04 * normal());
      data[at++] = mfi(conc[k] as number, bead.ec50) * 10 ** (0.02 * normal());
    }
  });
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
    ["$PAR", "4"],
    ["$TOT", String(data.length / 4)],
    ["$CYT", "FlowGo test file"],
    ["$WELLID", well],
  ];
  ["FSC-A", "SSC-A", "APC-A", "PE-A"].forEach((name, k) => {
    pairs.push([`$P${k + 1}N`, name], [`$P${k + 1}B`, "32"], [`$P${k + 1}E`, "0,0"], [`$P${k + 1}R`, "262144"]);
  });
  const text = `|${pairs.map(([key, value]) => `${key}|${value}`).join("|")}|`;
  const offset = (value: number) => String(value).padStart(8, " ");
  const head = `FCS3.1    ${offset(256)}${offset(256 + text.length - 1)}${offset(dataStart)}${offset(dataEnd)}${offset(0)}${offset(0)}`;
  const file = Buffer.alloc(dataStart + data.byteLength, 0x20);
  file.write(head, 0, "latin1");
  file.write(text, 256, "latin1");
  Buffer.from(data.buffer, data.byteOffset, data.byteLength).copy(file, dataStart);
  writeFileSync(path, file);
}

/** Standards C7 to C0 in A1 to A8 and B1 to B8, then the samples. */
function makeFiles(): string[] {
  mkdirSync(folder, { recursive: true });
  const paths: string[] = [];
  let seed = 1;
  for (const row of ["A", "B"]) {
    for (let col = 1; col <= 8; col++) {
      const level = 8 - col;
      const conc = level === 0 ? 0 : TOP / 4 ** (7 - level);
      const path = join(folder, `${row}${String(col).padStart(2, "0")}-Std.fcs`);
      writeWell(path, `${row}${col}`, BEADS.map(() => conc), seed++);
      paths.push(path);
    }
  }
  for (const [well, , conc] of SAMPLES) {
    const path = join(folder, `${well}-Sample.fcs`);
    writeWell(path, well, conc.map((c) => c / 2), seed++);
    paths.push(path);
  }
  return paths;
}

const config = {
  setup: {
    analytes: BEADS.map((b) => ({ name: b.name, set: b.set, bead_id: b.id, top_concentration: TOP, units: "pg/mL" })),
    standards: ["A", "B"].flatMap((row) =>
      Array.from({ length: 8 }, (_, k) => ({ well: `${row}${k + 1}`, level: 7 - k })),
    ),
    samples: SAMPLES.map(([well, sample]) => ({ well, sample, dilution: 2 })),
  },
};

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("the LEGENDplex screen finds the concentrations the plate was made with", async ({ page }) => {
  test.setTimeout(120_000);
  const paths = makeFiles();
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths });
  await engine(page, "legendplex.set", { config });
  await page.goto("/");

  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "LEGENDplex", exact: true }).click();
  await expect(page.getByRole("heading", { name: "LEGENDplex: analyte concentrations" })).toBeVisible();
  await expect(page.getByLabel("Analyte 1 name")).toHaveValue("IL-6");
  await expect(page.getByLabel("Wells of C7")).toHaveValue("A1, B1");
  await expect(page.getByLabel("Classification")).toHaveValue("APC-A");

  await page.getByRole("button", { name: "Run", exact: true }).click();
  const results = page.getByRole("region", { name: "LEGENDplex results" });
  const grid = results.getByRole("table", { name: "Concentrations" });
  await expect(grid.getByRole("row")).toHaveCount(4);
  await expect(results.locator(".legendplex-figure")).toHaveCount(3);
  await expect(results.locator(".qfacs-issues")).toHaveCount(0);
  for (const [, sample, conc] of SAMPLES) {
    const cells = grid.getByRole("row").filter({ has: page.getByRole("rowheader", { name: sample, exact: true }) }).locator(".legendplex-value");
    for (let k = 0; k < BEADS.length; k++) {
      const text = (await cells.nth(k).innerText()).split("\n")[0] as string;
      const value = Number(text.replace(/,/g, ""));
      expect(Math.abs(value / (conc[k] as number) - 1), `${sample} ${BEADS[k]?.name}: ${text}`).toBeLessThan(0.1);
    }
  }

  // Numbers open to their math: a sample, its well, the curve, a standard's beads, and the limits.
  const math = page.getByRole("dialog", { name: "The math" });
  const heading = (name: string | RegExp) => expect(math.getByRole("heading", { name, exact: typeof name === "string" })).toBeVisible();
  const picture = async (name: string) => {
    if (process.env.FLOWGO_SCREENSHOTS) await page.screenshot({ path: join(process.env.FLOWGO_SCREENSHOTS, `${name}.png`) });
  };
  await grid.locator(".legendplex-value").first().getByRole("button").click();
  await heading("IL-6, pg/mL");
  await math.getByRole("table", { name: "The sample's wells" }).getByRole("button", { name: "C1", exact: true }).click();
  await heading("IL-6 in the undiluted sample, pg/mL");
  await expect(math.locator(".math-steps li").last()).toContainText("× 2");
  await picture("legendplex-math-well");
  await math.locator(".math-inputs").getByRole("button").nth(1).click();
  await heading("a of the IL-6 curve: the MFI at no concentration");
  const fitted = math.getByRole("table", { name: "The standards and the curve" });
  await expect(fitted.locator("tbody tr")).toHaveCount(14);
  await picture("legendplex-math-curve");
  await fitted.getByRole("button", { name: "A1", exact: true }).click();
  await heading("MFI of IL-6: median of PE-A");
  await expect(math.getByRole("table", { name: "Which events count as A4" }).locator("tbody tr")).toHaveCount(3);
  await picture("legendplex-math-mfi");
  await page.keyboard.press("Escape");
  await expect(math).toBeHidden();
  await expect(grid).toBeVisible();
  const caption = results.locator(".legendplex-figure").first().locator("figcaption").getByRole("button");
  for (const [at, name] of [
    "Standard curve of IL-6",
    "R² of the IL-6 curve",
    "4PL or 5PL for IL-6: the p of the F-test",
    "Limit of detection of IL-6, pg/mL",
    "Limit of quantification of IL-6, pg/mL",
  ].entries()) {
    await caption.nth(at).click();
    await heading(name);
    if (at === 3) await picture("legendplex-math-lod");
    await page.keyboard.press("Escape");
  }
  await results.getByRole("button", { name: "See the math of C5 for IL-6" }).click();
  await heading("Recovery of standard C5 of IL-6, %");
  await page.keyboard.press("Escape");
  await expect(math).toBeHidden();

  // A QC limit is one step of undo, and the run follows it.
  const minBeads = page.getByLabel("Min beads");
  await minBeads.fill("1000");
  await minBeads.press("Enter");
  // Every value now has too few beads.
  await expect(grid.locator(".legendplex-value.flagged")).toHaveCount(9);
  const undo = page.getByRole("button", { name: "Undo", exact: true });
  await expect(undo).toHaveAttribute("title", /Set the LEGENDplex QC limits/);
  await undo.click();
  await expect(minBeads).toHaveValue("100");
  await expect(grid.locator(".legendplex-value.flagged")).not.toHaveCount(9);

  // Curve editing: exclude a C7 well from the first analyte; it shows as an X and can be restored.
  const first = BEADS[0]?.name as string;
  const wells = results.getByRole("table", { name: "Wells" });
  await results.getByText("Every well", { exact: true }).click();
  await wells.getByRole("button", { name: `Exclude A1 ${first}`, exact: true }).click();
  await expect(undo).toHaveAttribute("title", /Exclude LEGENDplex well A1/);
  const firstFigure = results.locator(".legendplex-figure").first();
  await expect(firstFigure.locator(".legendplex-excluded")).toHaveCount(1);
  await expect(wells.getByRole("button", { name: `Restore A1 ${first}` })).toBeVisible();
  await firstFigure.getByRole("button", { name: `Restore A1 to the ${first} curve` }).click();
  await expect(firstFigure.locator(".legendplex-excluded")).toHaveCount(0);

  // Per-analyte curve form, R² and LOQ in the caption.
  await firstFigure.getByLabel(`${first} curve form`).selectOption("fourpl");
  await expect(firstFigure.locator("figcaption")).toContainText("4PL");
  await expect(firstFigure.locator("figcaption")).toContainText("R²");
  await expect(firstFigure.locator("figcaption")).toContainText("LOQ");

  // Sample overlay: none until ticked.
  await expect(firstFigure.locator(".legendplex-sample")).toHaveCount(0);
  await grid.getByLabel("Show every sample on the curves").check();
  await expect(firstFigure.locator(".legendplex-sample")).not.toHaveCount(0);

  // The values-below-LOD switch is one step of undo.
  await page.getByText("Show concentrations below the LOD").click();
  await expect(undo).toHaveAttribute("title", /Show LEGENDplex values below the LOD/);

  // Two edits made faster than the engine answers are both kept, in the order they were made.
  let slow = true;
  await page.route("**/api/call", async (route) => {
    if (slow && route.request().postData()?.includes('"legendplex.set"')) {
      slow = false;
      await new Promise((done) => setTimeout(done, 700));
    }
    await route.continue();
  });
  await firstFigure.getByLabel(`${first} curve form`).selectOption("fivepl");
  await page.getByText("Show concentrations below the LOD").click();
  await expect(undo).toHaveAttribute("title", /Hide LEGENDplex values below the LOD/);
  const stored = (await engine<{ config: { setup: { analytes: { name: string; model: string }[]; settings: { show_below_lod: boolean } } } }>(page, "legendplex.get")).config.setup;
  expect(stored.analytes.find((analyte) => analyte.name === first)?.model).toBe("fivepl");
  expect(stored.settings.show_below_lod).toBe(false);
  await page.unroute("**/api/call");

  // Gating review: look at a well, drag an ID edge, save, stamp to every well, mark reviewed.
  const review = results.getByRole("region", { name: "Gating review" });
  const gated = review.getByRole("table", { name: "Gated wells" });
  await gated.getByRole("button", { name: "A1", exact: true }).click();
  await expect(review.getByRole("img", { name: "Bead scatter gates" })).toBeVisible();
  const edge = review.getByRole("button", { name: "A4 low edge" });
  await edge.scrollIntoViewIfNeeded();
  const box = await edge.boundingBox();
  if (box === null) throw new Error("no A4 edge");
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2 - 12, box.y + box.height / 2, { steps: 4 });
  await page.mouse.up();
  await review.getByRole("button", { name: "Save gates" }).click();
  await expect(undo).toHaveAttribute("title", /Edit the LEGENDplex gates of A1/);
  await expect(gated.getByRole("row").filter({ hasText: "edited" })).toHaveCount(1);
  await review.getByRole("button", { name: "Stamp to every well" }).click();
  await expect(gated.getByRole("row").filter({ hasText: "auto" })).toHaveCount(0);
  await expect(grid.locator(".legendplex-value").first()).not.toHaveText("–");
  await review.getByRole("button", { name: "Automatic gates" }).click();
  await expect(gated.getByRole("row").filter({ hasText: "edited" })).toHaveCount(await gated.getByRole("row").count() - 2);
  await gated.getByLabel("A1 reviewed").click();
  await expect(gated.getByLabel("A1 reviewed")).toBeChecked();
  await expect(undo).toHaveAttribute("title", /Mark LEGENDplex well A1 reviewed/);

  // The results workbook.
  const out = join(folder, "results.xlsx");
  page.once("dialog", (dialog) => void dialog.accept(out));
  await page.getByRole("button", { name: "Export results…" }).click();
  await expect(page.getByText("Exported the LEGENDplex results")).toBeVisible();
  expect(existsSync(out)).toBe(true);
  await page.getByRole("button", { name: "Dismiss" }).click();

  // Standards ordered by reporter MFI keep their levels on this plate.
  await page.getByRole("button", { name: "Order standards by reporter MFI" }).click();
  await expect(page.getByLabel("Wells of C7")).toHaveValue(/^(A1, B1|B1, A1)$/);

  // Replicate layout fills the sample wells from the files outside the standards.
  const layout = page.getByRole("group", { name: "Replicate layout" });
  await layout.getByLabel("Replicates", { exact: true }).fill("1");
  await layout.getByLabel("Replicates", { exact: true }).press("Enter");
  await layout.getByLabel("File order").selectOption("column");
  await layout.getByLabel("Sample name prefix").fill("P");
  await layout.getByLabel("Sample name prefix").press("Enter");
  await layout.getByRole("button", { name: "Fill sample wells" }).click();
  await expect(page.getByLabel("Sample wells")).toHaveValue("C1, P1, 1\nC2, P2, 1\nC3, P3, 1");
  await expect(undo).toHaveAttribute("title", /Lay out the LEGENDplex samples/);
  await undo.click();
  await expect(page.getByLabel("Sample wells")).toHaveValue(/Donor 1/);

  // A preloaded panel replaces the analytes.
  await page.getByLabel("Load a BioLegend panel").selectOption("Human Inflammation Panel 1 (13-plex)");
  await expect(page.getByLabel("Analyte 1 name")).toHaveValue("IL-1β");
  await expect(page.getByLabel("Analyte 6 bead ID")).toHaveValue("10");
  await undo.click();
  await expect(page.getByLabel("Analyte 1 name")).toHaveValue(first);

  if (process.env.FLOWGO_SCREENSHOTS) {
    await page.setViewportSize({ width: 1600, height: 1000 });
    await page.screenshot({ path: join(process.env.FLOWGO_SCREENSHOTS, "legendplex-screen.png") });
  }
  await engine(page, "workspace.close");
});
