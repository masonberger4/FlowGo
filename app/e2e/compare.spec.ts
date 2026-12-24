// A control behind the plot, against the real engine: its events in grey, and
// both percents of the picked gate, counted in the gate as drawn on the
// sample in focus.

import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "compare");
const NAMES = ["A01-stained.fcs", "A02-stained.fcs", "H12-control.fcs"];

async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

const polygon = (left: number, right: number) => ({
  type: "polygon",
  x: 0,
  y: 1,
  vertices: [[left, 2000], [right, 2000], [right, 60000], [left, 60000]],
});
const percent = (value: number) => `${value.toFixed(value >= 9.995 ? 1 : 2)}%`;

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

test("a control lies behind the plot with both percents, and stays while stepping", async ({ page }) => {
  mkdirSync(folder, { recursive: true });
  NAMES.forEach((name, index) => writeSyntheticFcs(join(folder, name), 6000 + 500 * index, 40 + index));
  await engine(page, "workspace.create", { path: join(scratch, "Compare.flowgo") });
  await engine(page, "samples.add", { paths: NAMES.map((name) => join(folder, name)) });
  const samples = await engine<{ id: number; name: string }[]>(page, "samples.list");
  const id = (start: string) => samples.find((sample) => sample.name.startsWith(start))?.id as number;
  const [first, second, control] = [id("A01"), id("A02"), id("H12")];
  const gate = await engine<{ ids: number[] }>(page, "gates.add", { sample: first, name: "Cells", gate: polygon(30000, 60000) });
  await engine(page, "gates.copy", { from: first, to: [second] });
  // The control's own gate of that name is elsewhere, and must not be used.
  await engine(page, "gates.add", { sample: control, name: "Cells", gate: polygon(150000, 200000) });

  /** What the engine gives for the control in the first sample's gate as it is now. */
  const expected = async () => {
    const rows = (await engine<{ populations: { id: number; gate: unknown }[] }>(page, "gates.tree", { sample: first })).populations;
    const added = await engine<{ ids: number[] }>(page, "gates.add", {
      sample: control,
      name: "Check",
      gate: rows.find((row) => row.id === gate.ids[0])?.gate,
    });
    const tree = await engine<{ populations: { id: number; of_parent: number }[] }>(page, "gates.tree", { sample: control });
    await engine(page, "gates.remove", { sample: control, ids: added.ids });
    return percent(tree.populations.find((row) => row.id === added.ids[0])?.of_parent as number);
  };
  const before = await expected();

  await page.goto("/");
  const canvas = page.locator("canvas[data-painted]");
  const legend = page.getByTestId("compare");
  const compare = page.getByRole("button", { name: /^Compare with: / });
  await page.getByRole("option", { name: /A01-stained/ }).first().click();
  await expect(canvas).toHaveAttribute("data-painted", "FSC-A|SSC-A");
  await expect(legend).toHaveCount(0);

  await compare.click();
  await page.getByRole("combobox", { name: "Find control sample" }).fill("h12");
  await page.keyboard.press("Enter");
  await expect(canvas).toHaveAttribute("data-behind", String(control));
  // No gate is picked, so there is nothing to give a percent of.
  await expect(legend).not.toContainText("%");
  await page.getByRole("treeitem", { name: /Cells/ }).click();
  await expect(legend).toContainText(/A01.*%.*H12-control.*%/);
  await expect(legend).toContainText(before);

  // Moving the gate counts the control again, in the gate where it now is.
  const surface = page.locator(".plot-overlay");
  await surface.focus();
  for (let step = 0; step < 6; step++) await page.keyboard.press("Shift+ArrowRight");
  await expect(legend).not.toContainText(before);
  await expect(page.locator(".moved-gate")).toBeVisible();
  await expect(legend).toBeVisible();
  const after = await expected();
  await expect(legend).toContainText(after);
  // The control's percent opens to its math, in the gate of the sample in front.
  await legend.getByRole("button").last().click();
  const math = page.getByRole("dialog", { name: "The math" });
  await expect(math).toContainText("Cells · H12-control");
  await expect(math).toContainText("is counted in the gates of A01-stained");
  const result = Number(await math.locator('[data-math="result"]').innerText());
  expect(percent(result)).toBe(after);
  await page.keyboard.press("Escape");
  await expect(math).toHaveCount(0);

  // It stays for the next sample, as a histogram too, and is hidden on the control itself.
  await page.getByRole("option", { name: /A02-stained/ }).first().click();
  await expect(legend).toContainText(/A02.*%.*H12-control.*%/);
  await expect(canvas).toHaveAttribute("data-behind", String(control));
  await page.getByLabel("Plot type").selectOption("histogram");
  await expect(canvas).toHaveAttribute("data-kind", "histogram");
  await expect(canvas).toHaveAttribute("data-behind", String(control));
  await page.getByLabel("Plot type").selectOption("density");
  await page.getByRole("option", { name: /H12-control/ }).first().click();
  await expect(canvas).toHaveAttribute("data-kind", "density");
  await expect(canvas).not.toHaveAttribute("data-behind");
  await expect(legend).toHaveCount(0);
  await expect(compare).toHaveText(/H12-control/);

  await page.getByRole("option", { name: /A01-stained/ }).first().click();
  await expect(legend).toBeVisible();
  await compare.click();
  await page.getByRole("listbox", { name: "control sample" }).getByRole("option", { name: "No control" }).click();
  await expect(legend).toHaveCount(0);
  await expect(canvas).not.toHaveAttribute("data-behind");
});

test("the tools stay on one row at 1366 px", async ({ page }) => {
  await page.setViewportSize({ width: 1366, height: 768 });
  await page.goto("/");
  await page.getByRole("option", { name: /A01-stained/ }).first().click();
  const button = page.getByRole("button", { name: /^Compare with: / });
  const sameRow = async () => {
    const mode = await page.getByLabel("Plots shown").boundingBox();
    const compare = await button.boundingBox();
    expect(Math.abs((mode?.y ?? 0) - (compare?.y ?? 99))).toBeLessThan(6);
  };
  await sameRow();
  // Nor does the name of a control start a second row, which would move the plot.
  await button.click();
  await page.getByRole("combobox", { name: "Find control sample" }).fill("h12");
  await page.keyboard.press("Enter");
  await expect(button).toHaveText(/H12-control/);
  await sameRow();
  // The system's font differs between computers, and this one is wide.
  await page.addStyleTag({ content: '* { font-family: "DejaVu Sans", Verdana !important }' });
  await sameRow();
});
