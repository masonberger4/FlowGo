import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

// A number in the statistics panel and in a table opens to its math, an
// input that is derived opens to its own, and Esc goes back one window at a
// time. The numbers themselves are checked in crates/flowgo-app/tests/math.rs.

const here = dirname(fileURLToPath(import.meta.url));
const FORTESSA = "fortessa_fcs3.0_float_be.fcs";
const fixture = resolve(here, "../../crates/flowgo-fcs/tests/data/public", FORTESSA);
const workspace = join(process.env.FLOWGO_E2E_DIR ?? "", "Math test.flowgo");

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

test("numbers open to their math", async ({ page }) => {
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [fixture] });
  const sample = (await engine<{ id: number }[]>(page, "samples.list"))[0]?.id;
  const vertices = [[20000, 0], [150000, 0], [150000, 150000], [20000, 150000]];
  await engine(page, "gates.add", { sample, name: "Cells", gate: { type: "polygon", x: 0, y: 1, vertices } });
  await engine(page, "tables.create", {
    name: "Shares",
    columns: [
      { kind: "statistic", path: ["Cells"], stat: "freq_parent", rename: "Share" },
      { kind: "formula", formula: '<Cell column="Share"/> / 100', rename: "Part" },
    ],
  });
  await page.goto("/");
  await page.getByRole("option", { name: /fortessa/ }).click();
  await page.getByRole("treeitem", { name: /Cells/ }).click();

  // A percentage, and from there the count it was made of.
  const panel = page.getByRole("region", { name: "Statistics" });
  const share = panel.locator('[data-stat="freq_parent"]');
  await share.getByRole("button").click();
  const math = page.getByRole("dialog", { name: "The math" });
  await expect(math.getByRole("heading", { name: "Percent of parent" })).toBeVisible();
  await expect(math).toContainText("100 × events in Cells ÷ events in All events");
  await expect(math.locator('[data-math="result"]')).toHaveText((await share.getAttribute("title")) ?? "");
  const events = (await panel.locator('[data-stat="count"]').innerText()).replace(/\D/g, "");
  await math.getByRole("button", { name: events, exact: true }).click();
  await expect(math.getByRole("heading", { name: "Count" })).toBeVisible();
  await expect(math.locator('[data-math="result"]')).toHaveText(events);
  await math.getByRole("button", { name: "Back" }).click();
  await expect(math.getByRole("heading", { name: "Percent of parent" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(math).toBeHidden();

  // A formula's cell, its input, and the row of means, over the table editor.
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "Tables…" }).click();
  const tables = page.getByRole("dialog", { name: "Tables" });
  const preview = tables.getByRole("table", { name: "Preview" });
  const row = preview.getByRole("row", { name: /fortessa/ });
  await row.getByRole("cell").nth(1).getByRole("button").click();
  await expect(math.getByRole("heading", { name: "Part" })).toBeVisible();
  await expect(math.locator(".math-steps li").last()).toContainText((await row.getByRole("cell").nth(1).innerText()).trim());
  await math.locator(".math-inputs").getByRole("button").click();
  await expect(math.getByRole("heading", { name: /Percent of parent/ })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(math).toBeHidden();
  await expect(tables).toBeVisible();
  await preview.getByRole("row", { name: /^Mean/ }).getByRole("cell").nth(0).getByRole("button").click();
  await expect(math.getByRole("heading", { name: "Mean of Share" })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(tables).toBeHidden();
  await engine(page, "workspace.close");
});
