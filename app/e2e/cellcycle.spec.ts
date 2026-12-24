import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// The cell cycle window, against the real engine. The made-up sample has no
// DNA dye, but its forward scatter has two peaks close to one and two times
// apart, which is enough for a model to be fitted and drawn.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "cellcycle");
const workspace = join(folder, "Cell cycle test.flowgo");

async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("a cell cycle is fitted to a population and drawn", async ({ page }) => {
  mkdirSync(folder, { recursive: true });
  writeSyntheticFcs(join(folder, "A01-Sample_001.fcs"), 20000, 3);
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [join(folder, "A01-Sample_001.fcs")] });
  await page.goto("/");
  await page.getByRole("option", { name: /A01-Sample_001/ }).click();
  await expect(page.getByRole("tree")).toHaveAttribute("aria-busy", "false");

  await page.getByRole("treeitem").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Analyze" }).click();
  await page.getByRole("menuitem", { name: "Cell cycle…" }).click();

  const sheet = page.getByRole("dialog", { name: "Cell cycle" });
  await expect(sheet).toBeVisible();
  // No DNA dye: the first fluorescence parameter is picked.
  await expect(sheet.getByLabel("DNA parameter")).toHaveValue("3");
  await sheet.getByLabel("DNA parameter").selectOption({ label: "FSC-A" });
  await sheet.getByLabel("Model").selectOption("dean_jett_fox");

  const table = sheet.getByRole("table", { name: "Cell cycle phases" });
  await expect(table).toBeVisible();
  await expect(sheet.getByRole("img", { name: /DNA histogram/ })).toBeVisible();
  const percents = await table.locator("tbody td:nth-child(2)").allTextContents();
  expect(percents).toHaveLength(3);
  const sum = percents.map(Number).reduce((a, b) => a + b, 0);
  expect(sum).toBeGreaterThan(99.8);
  expect(sum).toBeLessThan(100.2);

  // A fixed ratio is held exactly.
  await sheet.getByRole("checkbox", { name: /G2 = G1/ }).check();
  await expect(sheet.locator(".cc-facts dd").first()).toHaveText("2.000");

  // A number opens its math, with the same value, and an input opens its own.
  const math = page.getByRole("dialog", { name: "The math" });
  const share = table.locator("tbody tr").first().getByRole("button").first();
  const shown = Number(await share.textContent());
  await share.click();
  await expect(math.getByRole("heading", { level: 2 })).toHaveText(/^Percent in G0\/G1, /);
  await expect(math).toContainText("Dean-Jett-Fox");
  const last = math.locator(".math-steps li").last().locator("strong");
  expect(Number(await last.textContent())).toBeCloseTo(shown, 1);
  await math.locator(".math-inputs").getByRole("button").first().click();
  await expect(math.getByRole("heading", { level: 2 })).toHaveText(/^Events in G0\/G1, /);
  await expect(math.getByRole("table", { name: "The numbers of the model" }).locator("tbody tr")).toHaveCount(9);
  await page.keyboard.press("Escape");
  await expect(math).toHaveCount(0);
  await expect(sheet).toBeVisible();

  // The close button is in the top right corner of the window.
  const corner = await page.locator(".fj-sheet").boundingBox();
  const close = await page.locator(".fj-head").getByRole("button", { name: "Close" }).boundingBox();
  expect((corner?.x ?? 0) + (corner?.width ?? 0) - (close?.x ?? 0) - (close?.width ?? 0)).toBeLessThan(30);
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
});
