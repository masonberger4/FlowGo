import { existsSync } from "node:fs";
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
  await expect(math).toBeHidden();

  // The export has the math on a sheet of its own when it is asked for.
  const file = join(process.env.FLOWGO_E2E_DIR ?? "", "Shares with math.xlsx");
  await tables.getByRole("checkbox", { name: "With the math" }).check();
  page.once("dialog", (dialog) => void dialog.accept(file));
  await tables.getByRole("button", { name: "Export…" }).click();
  await expect(page.locator(".toast", { hasText: "The math is on the sheet Math." })).toBeVisible();
  expect(existsSync(file)).toBe(true);
  await page.keyboard.press("Escape");
  await expect(tables).toBeHidden();

  // The counts and percents of the gating tree and the sample list, by a right-click.
  const shown = (await share.getAttribute("title")) ?? "";
  for (const [row, group] of [
    [page.getByRole("treeitem", { name: /Cells/ }), "See the math"],
    [page.getByRole("option", { name: /fortessa/ }), "See the math of Cells"],
  ] as const) {
    await row.click({ button: "right" });
    await page.getByRole("menuitem", { name: group }).click();
    await page.getByRole("menuitem", { name: "Percent of parent" }).click();
    await expect(math.getByRole("heading", { name: "Percent of parent" })).toBeVisible();
    await expect(math.locator('[data-math="result"]')).toHaveText(shown);
    await page.keyboard.press("Escape");
    await expect(math).toBeHidden();
  }

  // The number of a well on the heat map.
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "Heat map", exact: true }).click();
  // Its number, since every well is an empty one until the plate is computed.
  await page.getByRole("gridcell", { name: /^A1: \d/ }).click();
  await page.getByLabel("Population").selectOption({ label: "Cells" });
  await page.getByLabel("Statistic").selectOption({ label: "Median" });
  await expect(page.getByRole("grid")).toHaveAttribute("aria-busy", "false");
  await page.locator(".heat-number").getByRole("button").click();
  await expect(math.getByRole("heading", { name: /^Median of/ })).toBeVisible();
  await expect(math).toContainText("Cells · fortessa");
  await page.keyboard.press("Escape");
  await expect(math).toBeHidden();
  await engine(page, "workspace.close");
});

test("an unmixed value opens to one event's detectors, matrix and autofluorescence", async ({ page }) => {
  await engine(page, "workspace.create", { path: join(process.env.FLOWGO_E2E_DIR ?? "", "Event math.flowgo") });
  await engine(page, "samples.add", { paths: [fixture] });
  const sample = (await engine<{ id: number }[]>(page, "samples.list"))[0]?.id;
  await engine(page, "comp.apply", {
    matrix: {
      name: "Panel",
      spectral: true,
      detectors: ["FITC-A", "PerCP-Cy5-5-A", "AmCyan-A", "PE-Texas Red-A"],
      outputs: [
        { detector: "FITC-A", label: "FITC" },
        { detector: "PE-Texas Red-A", label: "PE-Texas Red" },
        { detector: "AmCyan-A", label: "AF 1" },
      ],
      values: [1, 0.1, 0.2, 0.3, 0.02, 0.4, 0, 1, 0.6, 0.2, 1, 0.3],
    },
    samples: [sample],
    setup: { controls: [] },
  });
  await page.goto("/");
  await page.evaluate(() => window.localStorage.setItem("flowgo.statistics.parameters", '["FITC-A","Comp-FITC-A"]'));
  await page.reload();
  await page.getByRole("option", { name: /fortessa/ }).click();

  const panel = page.getByRole("region", { name: "Statistics" });
  const card = panel.locator('[data-parameter="Comp-FITC-A"]');
  await expect(panel.locator('[data-parameter="FITC-A"]').getByRole("button", { name: "See the math of one event" })).toHaveCount(0);
  await card.getByRole("button", { name: "See the math of one event" }).click();
  const math = page.getByRole("dialog", { name: "The math" });
  await expect(math.getByRole("heading", { name: /^FITC \(Comp-FITC-A\) of event \d+$/ })).toBeVisible();
  await expect(math.getByRole("table", { name: "The detectors of this event" }).getByRole("row")).toHaveCount(5);
  await expect(math.getByRole("table", { name: "Autofluorescence taken out" }).getByRole("row", { name: /^Taken out/ })).toBeVisible();
  // The event in the middle has the median's value: 11,585 events, so it is one of them.
  const median = await card.locator('[data-stat="median"]').getAttribute("title");
  await expect(math.locator('[data-math="result"]')).toHaveText(median ?? "");

  // Another event, typed and stepped to, and then another row of the matrix in that event.
  const event = math.getByRole("textbox", { name: "Event" });
  await event.fill("0");
  await expect(event).toHaveAttribute("aria-invalid", "true");
  await event.fill("7");
  await event.press("Enter");
  await expect(math.getByRole("heading", { name: "FITC (Comp-FITC-A) of event 7" })).toBeVisible();
  await math.getByRole("button", { name: "Next" }).click();
  await expect(math.getByRole("heading", { name: "FITC (Comp-FITC-A) of event 8" })).toBeVisible();
  await math.getByRole("table", { name: "Autofluorescence taken out" }).getByRole("button", { name: "AF 1" }).click();
  await expect(math.getByRole("heading", { name: "AF 1 (Comp-AmCyan-A) of event 8" })).toBeVisible();
  await expect(math.getByRole("table", { name: "Autofluorescence taken out" })).toHaveCount(0);
  await math.getByRole("button", { name: "Back" }).click();
  await expect(math.getByRole("heading", { name: "FITC (Comp-FITC-A) of event 8" })).toBeVisible();
  await page.keyboard.press("Escape");

  // The median itself opens to the event it was read from.
  await card.locator('[data-stat="median"]').getByRole("button").click();
  await expect(math.getByRole("heading", { name: "Median of FITC (Comp-FITC-A)" })).toBeVisible();
  await math.locator(".math-inputs").getByRole("button", { name: median ?? "", exact: true }).click();
  await expect(math.getByRole("heading", { name: /^FITC \(Comp-FITC-A\) of event/ })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(math).toBeHidden();
  await engine(page, "workspace.close");
});

test("a derived value opens to one event's formula", async ({ page }) => {
  await engine(page, "workspace.create", { path: join(process.env.FLOWGO_E2E_DIR ?? "", "Derived math.flowgo") });
  await engine(page, "samples.add", { paths: [fixture] });
  await engine(page, "derived.put", { name: "Ratio", formula: "[SSC-A] / [FSC-A]" });
  await engine(page, "derived.put", { name: "Log ratio", formula: "log([Ratio]) * 100" });
  await page.goto("/");
  await page.evaluate(() => window.localStorage.setItem("flowgo.statistics.parameters", '["Log ratio"]'));
  await page.reload();
  await page.getByRole("option", { name: /fortessa/ }).click();
  const card = page.getByRole("region", { name: "Statistics" }).locator('[data-parameter="Log ratio"]');
  await card.getByRole("button", { name: "See the math of one event" }).click();
  const math = page.getByRole("dialog", { name: "The math" });
  await expect(math.getByRole("heading", { name: /^Log ratio of event \d+$/ })).toBeVisible();
  await expect(math).toContainText("log([Ratio]) * 100");
  await expect(math.locator(".math-steps li").first()).toContainText("log(");
  await expect(math.locator('[data-math="result"]')).toHaveText((await card.locator('[data-stat="median"]').getAttribute("title")) ?? "");
  // The parameter it is made of is derived too.
  await math.locator(".math-inputs").getByRole("button").click();
  await expect(math.getByRole("heading", { name: /^Ratio of event \d+$/ })).toBeVisible();
  await expect(math.locator(".math-inputs").getByRole("button")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(math).toBeHidden();
  await engine(page, "workspace.close");
});
