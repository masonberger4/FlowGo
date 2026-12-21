import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Locator, type Page, test } from "@playwright/test";

// The gating tree and statistics panels, against the real engine. The
// gates are made through the engine's own commands, so these tests do not
// lean on the plot's drawing tools.

const here = dirname(fileURLToPath(import.meta.url));
/** The public FCS files of the reader's tests. */
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const workspace = join(scratch, "Panels test.flowgo");

/** A sample with scatter and fluorescence parameters, and one whose parameters have other names. */
const FORTESSA = "fortessa_fcs3.0_float_be.fcs";
const CALIBUR = "facscalibur_fcs2.0_int16.fcs";
const CYTEK = "cytek_xp5_fcs3.0_int24.fcs";

interface Row {
  id: number;
  name: string;
  parent: number | null;
  count: number | null;
  of_parent: number | null;
  of_total: number | null;
  problem?: string;
}

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

async function sampleId(page: Page, name: string): Promise<number> {
  const samples = await engine<{ id: number; name: string }[]>(page, "samples.list");
  const found = samples.find((sample) => sample.name === name);
  if (found === undefined) throw new Error(`No sample named ${name}.`);
  return found.id;
}

async function populations(page: Page, sample: number): Promise<Row[]> {
  return (await engine<{ populations: Row[] }>(page, "gates.tree", { sample })).populations;
}

async function parameterIndex(page: Page, sample: number, name: string): Promise<number> {
  const rows = await engine<{ index: number; name: string }[]>(page, "scales.list", { sample });
  const found = rows.find((row) => row.name === name);
  if (found === undefined) throw new Error(`No parameter named ${name}.`);
  return found.index;
}

const tree = (page: Page) => page.getByRole("tree");
const stats = (page: Page) => page.getByRole("region", { name: "Statistics" });
/** The line of a population, by its exact name. */
const line = (page: Page, name: string): Locator =>
  page.getByRole("treeitem").filter({ has: page.locator(".tree-label", { hasText: new RegExp(`^${escape(name)}$`) }) });
const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
/** The names of the lines as listed, top to bottom. */
const labels = (page: Page) => tree(page).locator(".tree-label");
const whole = (count: number) => count.toLocaleString("en-US");
const toast = (page: Page, text: string) => page.locator(".toast", { hasText: text });

/** Opens the interface and puts a sample in focus. */
async function focus(page: Page, name: string): Promise<void> {
  await page.getByRole("option", { name: new RegExp(escape(name)) }).click();
  await expect(page.locator(".inspector-sub").first()).toHaveText(name);
  await expect(tree(page)).toHaveAttribute("aria-busy", "false");
}

test.describe.configure({ mode: "serial" });

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("a sample without gates lists all its events and offers nothing to apply", async ({ page }) => {
  // A workspace of its own, whatever the tests before left open.
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [fixtures] });
  await page.goto("/");

  await expect(page.getByRole("region", { name: "Gating tree" })).toContainText("No sample in focus");
  await expect(stats(page)).toContainText("No sample in focus");

  await focus(page, FORTESSA);
  await expect(labels(page)).toHaveText(["All events"]);
  await expect(line(page, "All events")).toContainText("11,585");
  await expect(tree(page)).toContainText("No gates yet");
  await expect(page.getByRole("button", { name: "Apply to" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Rename the picked population" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Delete the picked population" })).toBeDisabled();
  await expect(stats(page).locator('[data-stat="count"]')).toHaveText("11,585");
});

test("lists every population under its parent with its count and frequencies", async ({ page }) => {
  const sample = await sampleId(page, FORTESSA);
  const fsc = await parameterIndex(page, sample, "FSC-A");
  const fscH = await parameterIndex(page, sample, "FSC-H");
  const ssc = await parameterIndex(page, sample, "SSC-A");
  const fitc = await parameterIndex(page, sample, "FITC-A");
  const add = async (name: string, parent: number | null, gate: Record<string, unknown>) =>
    (await engine<{ ids: number[] }>(page, "gates.add", { sample, name, parent, gate })).ids[0] ?? null;

  const cells = await add("Cells", null, { type: "rectangle", x: fsc, y: ssc, x_range: { min: 1100 }, y_range: { min: 0 } });
  const singlets = await add("Singlets", cells, {
    type: "polygon",
    x: fsc,
    y: fscH,
    vertices: [
      [0, 0],
      [200000, 0],
      [200000, 150000],
      [0, 6000],
    ],
  });
  await add("FITC+", singlets, { type: "range", x: fitc, range: { min: 12 } });
  await add("FITC-", singlets, { type: "range", x: fitc, range: { max: 12 } });
  await add("Large", null, { type: "ellipse", x: fsc, y: ssc, foci: [[40, 40], [90, 90]], distance: 120 });

  await page.goto("/");
  await focus(page, FORTESSA);
  // Children follow their parent, before the parent's next sibling.
  await expect(labels(page)).toHaveText(["All events", "Cells", "Singlets", "FITC+", "FITC-", "Large"]);
  await expect(line(page, "Cells")).toHaveAttribute("aria-level", "2");
  await expect(line(page, "Singlets")).toHaveAttribute("aria-level", "3");
  await expect(line(page, "FITC+")).toHaveAttribute("aria-level", "4");
  await expect(line(page, "Large")).toHaveAttribute("aria-level", "2");

  // Every line shows what the engine counted.
  const rows = await populations(page, sample);
  expect(rows).toHaveLength(5);
  for (const row of rows) {
    const cells = line(page, row.name).locator(".num");
    await expect(cells.nth(0)).toHaveText(whole(row.count ?? -1));
    // Shown in three significant digits.
    expect(Math.abs(Number(await cells.nth(1).innerText()) - (row.of_parent ?? -1))).toBeLessThan(0.06);
    expect(Math.abs(Number(await cells.nth(2).innerText()) - (row.of_total ?? -1))).toBeLessThan(0.06);
  }
  const count = (name: string) => rows.find((row) => row.name === name)?.count ?? 0;
  expect(count("Cells")).toBeGreaterThan(0);
  expect(count("Cells")).toBeLessThan(11585);
  expect(count("Singlets")).toBeLessThanOrEqual(count("Cells"));
  await expect(page.getByRole("button", { name: "Apply to" })).toBeEnabled();
});

test("a click shows a population's gate and a double-click plots its events", async ({ page }) => {
  await page.goto("/");
  await focus(page, FORTESSA);
  await expect(line(page, "All events")).toHaveAttribute("aria-selected", "true");
  await expect(line(page, "All events").locator(".shown-mark")).toBeVisible();

  await line(page, "Singlets").click();
  await expect(line(page, "Singlets")).toHaveAttribute("aria-selected", "true");
  await expect(stats(page).locator(".inspector-sub")).toHaveText("Cells / Singlets");
  // The plot turns to the gate: the events it was gated from, on the axes it was drawn on.
  const axis = (name: string) => page.getByLabel(`${name} axis parameter`).locator("option:checked");
  await expect(line(page, "Cells").locator(".shown-mark")).toBeVisible();
  await expect(axis("X")).toHaveText(/^FSC-A/);
  await expect(axis("Y")).toHaveText(/^FSC-H/);

  // Inside it the next gates are on a histogram.
  await line(page, "Singlets").dblclick();
  await expect(line(page, "Singlets").locator(".shown-mark")).toBeVisible();
  await expect(line(page, "Cells").locator(".shown-mark")).toHaveCount(0);
  await expect(page.getByRole("radio", { name: "Histogram" })).toBeChecked();
  await expect(axis("X")).toHaveText(/^FITC-A/);

  // The plot is as it was after a look at another screen.
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "Heat map", exact: true }).click();
  await page.getByRole("button", { name: "Samples", exact: true }).click();
  await expect(page.getByRole("radio", { name: "Histogram" })).toBeChecked();
  await expect(axis("X")).toHaveText(/^FITC-A/);

  // A gate on two parameters goes back to the plot type from before the histogram.
  await line(page, "Large").click();
  await expect(page.getByRole("radio", { name: "Density" })).toBeChecked();
  await expect(axis("Y")).toHaveText(/^SSC-A/);
  await expect(line(page, "All events").locator(".shown-mark")).toBeVisible();
  await line(page, "Singlets").click();

  // The arrow keys walk the list, and Enter plots the picked population.
  await page.keyboard.press("ArrowDown");
  await expect(line(page, "FITC+")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Enter");
  await expect(line(page, "FITC+").locator(".shown-mark")).toBeVisible();
  await page.keyboard.press("Home");
  await expect(line(page, "All events")).toHaveAttribute("aria-selected", "true");
});

test("closes a branch and opens it again", async ({ page }) => {
  await page.goto("/");
  await focus(page, FORTESSA);
  await page.getByRole("button", { name: "Close Singlets" }).click();
  await expect(labels(page)).toHaveText(["All events", "Cells", "Singlets", "Large"]);
  await expect(line(page, "Singlets")).toHaveAttribute("aria-expanded", "false");
  await page.getByRole("button", { name: "Open Singlets" }).click();
  await expect(labels(page)).toHaveText(["All events", "Cells", "Singlets", "FITC+", "FITC-", "Large"]);

  // With the keys: left closes, right opens.
  await line(page, "Cells").click();
  await page.keyboard.press("ArrowLeft");
  await expect(labels(page)).toHaveText(["All events", "Cells", "Large"]);
  await page.keyboard.press("ArrowRight");
  await expect(line(page, "FITC-")).toBeVisible();
});

test("shows the statistics of the picked population for the chosen parameters", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto("/");
  await focus(page, FORTESSA);
  const sample = await sampleId(page, FORTESSA);
  const fitc = await parameterIndex(page, sample, "FITC-A");
  const rows = await populations(page, sample);
  const singlets = rows.find((row) => row.name === "Singlets");
  if (singlets === undefined) throw new Error("The tree has no Singlets.");

  // All events have no parent, and are all of the sample.
  const panel = stats(page);
  await expect(panel.locator('[data-stat="freq_parent"]')).toHaveText("–");
  await expect(panel.locator('[data-stat="freq_total"]')).toHaveText("100%");
  await expect(panel).toContainText("Choose parameters");

  await line(page, "Singlets").click();
  await expect(panel.locator('[data-stat="count"]')).toHaveText(whole(singlets.count ?? -1));
  // The full value is in the tooltip. Its parent's parent is all events.
  const full = async (stat: string) => Number(await panel.locator(`[data-stat="${stat}"]`).getAttribute("title"));
  expect(await full("freq_parent")).toBeCloseTo(singlets.of_parent ?? -1, 9);
  expect(await full("freq_grandparent")).toBeCloseTo(singlets.of_total ?? -1, 9);
  expect(await full("freq_total")).toBeCloseTo(singlets.of_total ?? -1, 9);
  await expect(panel.locator(".stat-share").nth(0)).toContainText("Cells");
  await expect(panel.locator(".stat-share").nth(1)).toContainText("All events");

  // Choose two parameters; each gets a card with the engine's numbers.
  await panel.getByRole("button", { name: "Choose" }).click();
  const picker = page.getByRole("dialog", { name: "Parameters to show statistics for" });
  await picker.getByRole("searchbox").fill("fitc");
  await expect(picker.getByRole("checkbox")).toHaveCount(1);
  await picker.getByRole("checkbox", { name: "FITC-A" }).check();
  await picker.getByRole("searchbox").fill("");
  await picker.getByRole("checkbox", { name: "FSC-A", exact: true }).check();
  await page.keyboard.press("Escape");
  await expect(picker).toHaveCount(0);
  await expect(panel.getByRole("button", { name: "2 of 11" })).toBeVisible();
  await expect(panel.locator(".stat-card")).toHaveCount(2);

  const wanted = ["median", "mean", "geometric_mean", "sd", "cv", "robust_sd", "robust_cv"];
  const reply = await engine<{ values: (number | null)[] }>(page, "stats.compute", {
    sample,
    requests: wanted.map((stat) => ({ population: singlets.id, stat, parameter: fitc })),
  });
  const card = panel.locator('.stat-card[data-parameter="FITC-A"]');
  for (const [index, stat] of wanted.entries()) {
    const value = reply.values[index];
    expect(value).not.toBeNull();
    await expect(card.locator(`[data-stat="${stat}"]`)).toHaveAttribute("title", String(value));
  }

  // Another population, other numbers; the choice of parameters stays.
  const before = await card.locator('[data-stat="median"]').getAttribute("title");
  await line(page, "FITC+").click();
  await expect(panel.locator(".inspector-sub")).toHaveText("Cells / Singlets / FITC+");
  await expect(card.locator('[data-stat="median"]')).not.toHaveAttribute("title", before ?? "");
  await expect(panel.locator(".stat-card")).toHaveCount(2);

  // The choice is kept by name: a sample without these parameters shows none of them.
  await focus(page, CALIBUR);
  await expect(panel.locator(".stat-card")).toHaveCount(0);
  await focus(page, FORTESSA);
  await expect(panel.locator(".stat-card")).toHaveCount(2);

  // Copied as text for a spreadsheet, with the numbers in full.
  await line(page, "Singlets").click();
  await expect(card.locator('[data-stat="median"]')).toHaveAttribute("title", String(reply.values[0]));
  await panel.getByRole("button", { name: "Copy these statistics" }).click();
  await expect(toast(page, "Copied the statistics")).toBeVisible();
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  expect(copied).toContain(`Sample\t${FORTESSA}\nPopulation\tCells / Singlets\nCount\t${singlets.count}\n`);
  expect(copied).toContain(`\nFITC-A\t${reply.values.join("\t")}\n`);

  // Taking a parameter out removes its card.
  await card.hover();
  await card.getByRole("button", { name: "Take FITC-A out" }).click();
  await expect(panel.locator(".stat-card")).toHaveCount(1);
});

test("renames a population in place, and undo gives the old name back", async ({ page }) => {
  await page.goto("/");
  await focus(page, FORTESSA);
  await line(page, "FITC+").click();
  await line(page, "FITC+").dblclick();

  await page.keyboard.press("F2");
  const field = page.getByRole("textbox", { name: "New name of FITC+" });
  await expect(field).toBeFocused();
  await field.fill("Bright");
  await field.press("Enter");
  await expect(labels(page)).toHaveText(["All events", "Cells", "Singlets", "Bright", "FITC-", "Large"]);
  // It stays picked and plotted under its new name.
  await expect(line(page, "Bright")).toHaveAttribute("aria-selected", "true");
  await expect(line(page, "Bright").locator(".shown-mark")).toBeVisible();
  await expect(stats(page).locator(".inspector-sub")).toHaveText("Cells / Singlets / Bright");

  // Escape leaves the name alone, and so does an empty name.
  await page.getByRole("button", { name: "Rename the picked population" }).click();
  const again = page.getByRole("textbox", { name: "New name of Bright" });
  await again.fill("Never");
  await again.press("Escape");
  await expect(again).toHaveCount(0);
  await expect(line(page, "Bright")).toBeVisible();
  await line(page, "Bright").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Rename" }).click();
  await again.fill("   ");
  await again.press("Enter");
  await expect(line(page, "Bright")).toBeVisible();
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", /Rename/);

  await page.getByRole("button", { name: "Undo" }).click();
  await expect(line(page, "FITC+")).toBeVisible();
  await expect(line(page, "Bright")).toHaveCount(0);
});

test("deletes a population with what is gated from it, and undo brings it all back", async ({ page }) => {
  await page.goto("/");
  await focus(page, FORTESSA);
  await line(page, "FITC-").dblclick();
  await line(page, "Singlets").click();
  await page.keyboard.press("Delete");
  await expect(labels(page)).toHaveText(["All events", "Cells", "Large"]);
  await expect(toast(page, "Deleted Singlets and 2 populations gated from it")).toBeVisible();
  // What was picked and what was plotted went with it: both step up to its parent.
  await expect(line(page, "Cells")).toHaveAttribute("aria-selected", "true");
  await expect(line(page, "Cells").locator(".shown-mark")).toBeVisible();

  await page.getByRole("button", { name: "Undo" }).click();
  await expect(labels(page)).toHaveText(["All events", "Cells", "Singlets", "FITC+", "FITC-", "Large"]);

  // A population with nothing under it goes quietly, from the right-click menu too.
  await line(page, "Large").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await expect(line(page, "Large")).toHaveCount(0);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(line(page, "Large")).toBeVisible();
});

test("applies the gates to the selected samples only, or to all the others", async ({ page }) => {
  await page.goto("/");
  const calibur = await sampleId(page, CALIBUR);
  const cytek = await sampleId(page, CYTEK);

  // Select two samples, with the one that has the gates in focus.
  await page.getByRole("option", { name: new RegExp(escape(CYTEK)) }).click();
  await page.getByRole("option", { name: new RegExp(escape(FORTESSA)) }).click({ modifiers: ["ControlOrMeta"] });
  await expect(page.locator(".inspector-sub").first()).toHaveText(FORTESSA);
  await expect(line(page, "Singlets")).toBeVisible();

  await page.getByRole("button", { name: "Apply to" }).click();
  await expect(page.getByRole("menuitem", { name: /All other samples/ })).toContainText("5");
  await page.getByRole("menuitem", { name: /The selected samples/ }).click();
  await expect(toast(page, "Applied these gates to 1 sample.")).toBeVisible();
  expect(await populations(page, cytek)).toHaveLength(5);
  expect(await populations(page, calibur)).toHaveLength(0);

  // One step of undo takes them off again.
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(page.getByRole("button", { name: "Redo" })).toBeEnabled();
  expect(await populations(page, cytek)).toHaveLength(0);

  await page.getByRole("button", { name: "Apply to" }).click();
  await page.getByRole("menuitem", { name: /All other samples/ }).click();
  await expect(toast(page, "Applied these gates to 5 other samples.")).toBeVisible();
  expect(await populations(page, calibur)).toHaveLength(5);

  // A sample that lacks a gate's parameter lists the population and says why it has no count.
  await focus(page, CALIBUR);
  await expect(labels(page)).toHaveText(["All events", "Cells", "Singlets", "FITC+", "FITC-", "Large"]);
  await expect(line(page, "Cells")).toContainText("This sample has no parameter named FSC-A.");
  await expect(line(page, "Cells").locator(".num")).toHaveCount(0);
  await line(page, "Cells").click();
  await expect(stats(page)).toContainText("No statistics for this population");
  await expect(stats(page)).toContainText("This sample has no parameter named FSC-A.");
});

test("leaves no workspace open for the tests that follow", async ({ page }) => {
  await engine(page, "workspace.close");
  await page.goto("/");
  await expect(page.locator(".statusbar")).toContainText("No workspace open");
});
