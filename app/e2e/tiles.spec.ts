// Several plots at once, against the real engine: the gating path of one
// sample and the same plot for every well of a made-up plate.

import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { axisTitle, openScale, pickAxis } from "./axes";
import { writeSyntheticFcs } from "./synthetic";

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "tiles");
const ROWS = ["A", "B", "C", "D", "E", "F", "G", "H"];

async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

const tiles = (page: Page) => page.locator(".plot-tile");
const mode = (page: Page) => page.getByLabel("Plots shown");

test.describe.configure({ mode: "serial" });

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test.afterAll(async ({ browser }) => {
  const page = await browser.newPage();
  await engine(page, "workspace.close");
  await page.close();
});

test("the gating path has a plot for each gate", async ({ page }) => {
  mkdirSync(folder, { recursive: true });
  const names = ROWS.flatMap((row) => Array.from({ length: 12 }, (_, at) => `${row}${String(at + 1).padStart(2, "0")}-made.fcs`));
  names.forEach((name, index) => writeSyntheticFcs(join(folder, name), 2000 + index, 100 + index));
  await engine(page, "workspace.create", { path: join(scratch, "Several plots.flowgo") });
  await engine(page, "samples.add", { paths: names.map((name) => join(folder, name)) });
  const samples = await engine<{ id: number; name: string }[]>(page, "samples.list");
  const first = samples.find((sample) => sample.name.startsWith("A01"))?.id as number;
  const cells = await engine<{ ids: number[] }>(page, "gates.add", {
    sample: first,
    name: "Cells",
    gate: { type: "polygon", x: 0, y: 1, vertices: [[30000, 5000], [100000, 5000], [100000, 60000], [30000, 60000]] },
  });
  await engine(page, "gates.add", {
    sample: first,
    name: "T cells",
    parent: cells.ids[0],
    gate: { type: "polygon", x: 3, y: 1, vertices: [[1000, 0], [200000, 0], [200000, 100000], [1000, 100000]] },
  });
  // Every well but H12 has the gates.
  const last = samples.find((sample) => sample.name.startsWith("H12"))?.id;
  await engine(page, "gates.copy", { from: first, to: samples.map((sample) => sample.id).filter((id) => id !== first && id !== last) });

  await page.goto("/");
  await page.getByRole("option", { name: /A01-made/ }).click();
  await mode(page).selectOption({ label: "Gating path" });
  // Nothing is picked: the first gate alone.
  await expect(tiles(page)).toHaveCount(1);
  await page.getByRole("treeitem", { name: /T cells/ }).click();
  await expect(tiles(page)).toHaveCount(2);
  await expect(tiles(page).nth(0)).toHaveAttribute("data-shows", "FSC-A|SSC-A");
  await expect(tiles(page).nth(1)).toHaveAttribute("data-shows", "B530-A|SSC-A");
  await expect(tiles(page).nth(1)).toHaveAttribute("data-gates", "1");
  await expect(tiles(page).nth(1)).toContainText("Cells › T cells");

  await tiles(page).nth(0).click();
  await expect(mode(page)).toHaveValue("one");
  await expect(page.locator("canvas[data-painted]")).toHaveAttribute("data-painted", "FSC-A|SSC-A");
});

test("the empty gating path leads to One plot", async ({ page }) => {
  await page.goto("/");
  await page.getByPlaceholder("Filter by name, well or plate").fill("H12");
  await page.getByRole("option", { name: /H12-made/ }).click();
  await mode(page).selectOption({ label: "Gating path" });
  await expect(page.locator(".plot-empty")).toContainText("No gates yet");
  await page.getByRole("button", { name: "Go to One plot" }).click();
  await expect(mode(page)).toHaveValue("one");
});

test("letters pick the gate tools, N changes the sample and ? lists the keys", async ({ page }) => {
  await page.goto("/");
  const sample = (name: string) => page.getByRole("option", { name: new RegExp(`${name}-made`) });
  const tool = (name: string) => page.getByRole("radio", { name, exact: true });
  await sample("A01").click();
  await expect(tool("Polygon gate")).toBeEnabled();
  const letters = { P: "Polygon gate", R: "Rectangle gate", E: "Ellipse gate", Q: "Quadrant gate", B: "Bisector gate", A: "Auto gate", S: "Select" };
  for (const [key, name] of Object.entries(letters)) {
    // A key is ignored while the plot is being counted again, when the tools are off, so it is pressed until it takes.
    await expect(async () => {
      await page.keyboard.press(key.toLowerCase());
      await expect(tool(name)).toBeChecked({ timeout: 500 });
    }).toPass({ timeout: 5000 });
  }
  // The range gate is for histograms.
  await page.keyboard.press("h");
  await expect(tool("Select")).toBeChecked();
  await page.getByLabel("Plot type").selectOption({ label: "Histogram" });
  await page.getByLabel("Plot type").blur();
  await expect(tool("Range gate")).toBeEnabled();
  await page.keyboard.press("h");
  await expect(tool("Range gate")).toBeChecked();
  await page.getByLabel("Plot type").selectOption({ label: "Density" });
  await page.getByLabel("Plot type").blur();

  await page.keyboard.press("n");
  await expect(sample("A02")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Shift+N");
  await expect(sample("A01")).toHaveAttribute("aria-selected", "true");

  // Letters do nothing in a field, or under the list of keys.
  const filter = page.getByPlaceholder("Filter by name, well or plate");
  await filter.pressSequentially("p?n");
  await expect(filter).toHaveValue("p?n");
  await filter.fill("");
  await filter.blur();
  const list = page.getByRole("dialog", { name: "Keyboard shortcuts" });
  await expect(list).toBeHidden();
  await expect(sample("A01")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("?");
  await expect(list).toContainText("Polygon gate");
  await page.keyboard.press("p");
  await page.keyboard.press("n");
  await page.keyboard.press("Escape");
  await expect(list).toBeHidden();
  await expect(tool("Select")).toBeChecked();
  await expect(sample("A01")).toHaveAttribute("aria-selected", "true");
});

test("Esc closes every full screen, after what is open or typed in on it", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("option", { name: /A01-made/ }).click();
  const workbench = page.locator(".workbench");
  // On a screen of its own the button also names it.
  const analyze = page.getByRole("button", { name: /^Analyze/ });
  for (const [item, screen] of [
    [/Compensation/, ".comp-screen"],
    [/qFACS/, ".qfacs-screen"],
    [/LEGENDplex/, ".legendplex-screen"],
    [/Heat map/, ".heat-screen"],
  ] as const) {
    await analyze.click();
    await page.getByRole("menuitem", { name: item }).click();
    await expect(page.locator(screen)).toBeVisible();
    // An open menu goes first.
    await analyze.click();
    await expect(page.getByRole("menu")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menu")).toBeHidden();
    await expect(page.locator(screen)).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(workbench).toBeVisible();
  }

  await page.getByRole("button", { name: "Layouts" }).click();
  await expect(page.locator(".layouts-screen")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(workbench).toBeVisible();

  // A dialog on a screen, with text in its filter: the field, the dialog, then the screen.
  await analyze.click();
  await page.getByRole("menuitem", { name: /Compensation/ }).click();
  await page.getByRole("button", { name: "Add controls…" }).click();
  const picker = page.getByRole("dialog", { name: "Add control samples" });
  await picker.getByRole("textbox").fill("A0");
  await page.keyboard.press("Escape");
  await expect(picker).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(picker).toBeHidden();
  await expect(page.locator(".comp-screen")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(workbench).toBeVisible();
});

test("all wells repeats the plot across the plate, and a click opens a well", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("option", { name: /A01-made/ }).click();
  await mode(page).selectOption({ label: "All wells" });
  await expect(tiles(page)).toHaveCount(96);
  await expect(tiles(page).first()).toHaveAttribute("data-state", "ready");
  await expect(tiles(page).first()).toContainText("2,000");
  await expect(tiles(page).first()).toHaveAttribute("data-gates", "1");
  await expect(tiles(page).first()).toHaveAttribute("aria-current", "true");
  // Only the plots near the window have a picture.
  expect(await page.locator(".plot-tile canvas").count()).toBeLessThan(96);

  // The gating tree moves every well to its gate. H12 lacks the population.
  await page.getByRole("treeitem", { name: /T cells/ }).click();
  await expect(tiles(page).first()).toHaveAttribute("data-shows", "B530-A|SSC-A");
  await tiles(page).last().scrollIntoViewIfNeeded();
  await expect(tiles(page).last()).toHaveAttribute("data-state", "problem");
  await expect(tiles(page).last()).toContainText("No Cells here.");

  const well = tiles(page).filter({ hasText: "H11" });
  await expect(well).toHaveAttribute("data-state", "ready");
  await well.click();
  await expect(mode(page)).toHaveValue("one");
  await expect(page.locator(".plot-title h2")).toHaveText(/^H11/);
  // Going back finds the well that was opened.
  await mode(page).selectOption({ label: "All wells" });
  await expect(well).toBeInViewport();
  await expect(well).toHaveAttribute("aria-current", "true");

  // The row under the wells changes the axes of all of them, and their scale.
  await pickAxis(page, "Y", "R670-A");
  await expect(well).toHaveAttribute("data-shows", "B530-A|R670-A");
  await openScale(page, "Y");
  const editor = page.getByRole("form", { name: "Y axis scale" });
  await expect(editor.getByLabel("Scale", { exact: true })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(editor).toBeHidden();
  await expect(axisTitle(page, "Y")).toBeFocused();
});

test("all wells can show the selected samples only", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("option", { name: /A01-made/ }).click();
  await page.getByRole("option", { name: /A03-made/ }).click({ modifiers: ["Control"] });
  await mode(page).selectOption({ label: "All wells" });
  await expect(tiles(page)).toHaveCount(2);
  await page.getByLabel("Samples shown").selectOption("plate");
  await expect(tiles(page)).toHaveCount(96);
  await page.getByLabel("Samples shown").selectOption("selected");
  // Opening one keeps the selection.
  await tiles(page).first().click();
  await expect(page.getByText("2 samples selected")).toBeVisible();
});

test("Fit shows the whole plate, and the list the picked population's percent and count", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("option", { name: /A01-made/ }).click();
  await expect(page.locator(".sample-columns")).toContainText("Events");
  await page.getByRole("treeitem", { name: /Cells/ }).first().click();
  await expect(page.locator(".sample-columns")).toContainText("Cells %");
  const cells = page.locator('.gate-tree [role="treeitem"]').filter({ hasText: "Cells" }).first();
  const row = page.getByRole("option", { name: /A01-made/ });
  await expect(row.locator(".col-percent")).toHaveText(/\d/);
  await expect(cells).toContainText(await row.locator(".col-percent").innerText());
  await expect(cells).toContainText(await row.locator(".col-count").innerText());

  await mode(page).selectOption({ label: "All wells" });
  await page.getByRole("radio", { name: "Fit" }).click();
  await expect(tiles(page)).toHaveCount(96);
  const overflow = () =>
    page.locator(".plot-tiles").evaluate((box) => [box.scrollWidth - box.clientWidth, box.scrollHeight - box.clientHeight]);
  await expect.poll(overflow).toEqual([0, 0]);
  await expect(page.locator('.plot-tile[data-state="ready"]')).toHaveCount(96);
  await expect(tiles(page).first()).toHaveAttribute("title", /A01-made.*Cells \d/);
  await page.getByRole("treeitem", { name: /All events/ }).click();
  await expect(page.locator(".sample-columns")).toContainText("Events");
  // The gating path has no Fit.
  await mode(page).selectOption({ label: "Gating path" });
  await expect(page.getByRole("radio", { name: "Fit" })).toHaveCount(0);
  await mode(page).selectOption({ label: "One plot" });
});

test("a moved gate is offered to the other wells, and marks the one it left behind", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("option", { name: /A01-made/ }).click();
  await page.getByRole("treeitem", { name: /Cells/ }).first().click();
  const offer = page.locator(".moved-gate");
  await expect(offer).toHaveCount(0);
  const surface = page.locator(".plot-overlay");
  const nudge = async () => {
    await surface.focus();
    for (let step = 0; step < 12; step++) await page.keyboard.press("Shift+ArrowRight");
  };
  await nudge();
  await expect(offer).toContainText("Cells changed on A01");
  // Undo takes the offer away with the change.
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(offer).toHaveCount(0);

  await nudge();
  const percent = (name: RegExp) => page.getByRole("option", { name }).locator(".col-percent");
  await expect(percent(/A01-made/)).toHaveClass(/odd/);
  await expect(percent(/B02-made/)).not.toHaveClass(/odd/);
  // The mark says why, and the rest of the plate is there to compare.
  await expect(percent(/A01-made/)).toHaveAttribute("title", /points from the median of its plate/);
  await page.getByRole("option", { name: /A01-made/ }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Why Cells is marked" }).click();
  const math = page.getByRole("dialog", { name: "The math" });
  await expect(math.locator('[data-math="result"]')).toHaveText("marked as far from the plate");
  // H12 has no gates, so it is not among them.
  await expect(math.getByRole("table", { name: "The samples compared" }).locator("tbody tr")).toHaveCount(95);
  await math.getByRole("button", { name: "Close the math" }).click();
  await offer.getByRole("button", { name: /^Apply to (plate|all)$/ }).click();
  await expect(page.getByText(/Applied these gates to 95/)).toBeVisible();
  await expect(offer).toHaveCount(0);
  await expect(percent(/A01-made/)).not.toHaveClass(/odd/);

  // On another well the gate says that it is a copy, and of which one.
  await page.getByRole("option", { name: /B02-made/ }).click();
  await page.getByRole("treeitem", { name: /Cells/ }).first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Why the gate is here" }).click();
  await expect(math).toContainText("whose gates were applied to this sample");
  await expect(math).toContainText("no record of a rule");
  await math.getByRole("button", { name: "Close the math" }).click();
});
