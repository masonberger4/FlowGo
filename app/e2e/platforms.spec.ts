import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// The proliferation and kinetics windows, against the real engine. The
// made-up sample has no dye and no time parameter: its CD3 stain has a bright
// peak to fit generations to, and the event number stands in for time.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";

async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

test.beforeEach(async ({ page }, info) => {
  page.on("pageerror", (error) => {
    throw error;
  });
  // A folder of its own for each test: a workspace is never replaced.
  const folder = join(scratch, `platforms-${info.title.split(" ")[1]}`);
  const workspace = join(folder, "Platforms test.flowgo");
  mkdirSync(folder, { recursive: true });
  writeSyntheticFcs(join(folder, "A01-Sample_001.fcs"), 20000, 5);
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [join(folder, "A01-Sample_001.fcs")] });
  await page.goto("/");
  await page.getByRole("option", { name: /A01-Sample_001/ }).click();
  await expect(page.getByRole("tree")).toHaveAttribute("aria-busy", "false");
});

test("a proliferation model is fitted to a population and drawn", async ({ page }) => {
  await page.getByRole("treeitem").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Analyze" }).click();
  await page.getByRole("menuitem", { name: "Proliferation…" }).click();

  const sheet = page.getByRole("dialog", { name: "Proliferation" });
  await expect(sheet).toBeVisible();
  // No dye: the first fluorescence parameter is picked.
  await expect(sheet.getByLabel("Dye parameter")).toHaveValue("3");
  await sheet.getByLabel("Fix Ratio").check();
  await sheet.getByLabel("Generations").selectOption("3");

  const table = sheet.getByRole("table", { name: "Generations" });
  await expect(table.locator("tbody tr")).toHaveCount(3);
  await expect(sheet.getByRole("img", { name: /Dye histogram/ })).toBeVisible();
  const percents = (await table.locator("tbody td:nth-child(2)").allTextContents()).map(Number);
  const sum = percents.reduce((a, b) => a + b, 0);
  expect(sum).toBeGreaterThan(99.8);
  expect(sum).toBeLessThan(100.2);
  const facts = sheet.getByRole("definition");
  await expect(facts.nth(5)).toHaveText("0.500");

  // The division index opens to the generations it is made of.
  const math = page.getByRole("dialog", { name: "The math" });
  await facts.first().getByRole("button").click();
  await expect(math.getByRole("heading", { level: 2 })).toHaveText(/^Division index, /);
  const generations = math.getByRole("table", { name: "The generations" });
  await expect(generations.locator("tbody tr")).toHaveCount(3);
  const value = await math.locator(".math-steps li").last().locator("strong").textContent();
  await expect(facts.first()).toHaveText(Number(value).toFixed(3));
  await generations.getByRole("button", { name: "1", exact: true }).click();
  await expect(math.getByRole("heading", { level: 2 })).toHaveText(/^Events in generation 1, /);
  await page.keyboard.press("Escape");
  await expect(math).toHaveCount(0);

  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
});

test("a kinetics curve is drawn and a dragged range is summarised", async ({ page }) => {
  await page.getByRole("treeitem").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Analyze" }).click();
  await page.getByRole("menuitem", { name: "Kinetics…" }).click();

  const sheet = page.getByRole("dialog", { name: "Kinetics" });
  await expect(sheet).toBeVisible();
  await expect(sheet.getByLabel("Y parameter")).toHaveValue("3");
  const chart = sheet.getByRole("img", { name: /Kinetics curve/ });
  await expect(chart).toBeVisible();
  await expect(sheet.locator(".cc-facts")).toContainText("Event number");

  const box = await chart.boundingBox();
  if (!box) throw new Error("no chart");
  await page.mouse.move(box.x + box.width * 0.2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.5, box.y + box.height / 2, { steps: 5 });
  await page.mouse.up();

  const table = sheet.getByRole("table", { name: "Time ranges" });
  await expect(table.locator("tbody tr")).toHaveCount(1);
  // Event numbers: the range covers about 30% of the 20,000 events.
  const dt = Number((await table.locator("tbody tr td").nth(7).textContent())?.replace(/,/g, ""));
  expect(dt).toBeGreaterThan(5000);
  expect(dt).toBeLessThan(7000);

  // The mean of the range opens to its points, and a point to its events.
  const math = page.getByRole("dialog", { name: "The math" });
  await table.locator("tbody tr td").nth(4).getByRole("button").click();
  await expect(math.getByRole("heading", { level: 2 })).toHaveText(/^Mean Y, /);
  const points = math.getByRole("table", { name: "The points of the curve in the range" });
  await points.locator("tbody").getByRole("button").first().click();
  await expect(math.getByRole("heading", { level: 2 })).toHaveText(/^Median in bin \d+, /);
  await page.keyboard.press("Escape");
  await expect(math).toHaveCount(0);

  // Percent over a threshold taken from that range as baseline.
  await sheet.getByLabel("Statistic").selectOption("percent_over_threshold");
  await expect(sheet.locator(".cc-facts")).toContainText("Threshold");
  await sheet.locator(".cc-facts").getByRole("button").last().click();
  await expect(math.getByRole("heading", { level: 2 })).toHaveText(/^Threshold, /);
  await page.keyboard.press("Escape");

  await sheet.getByRole("button", { name: "Remove range 1" }).click();
  await expect(sheet.getByRole("status")).toContainText("baseline");
});
