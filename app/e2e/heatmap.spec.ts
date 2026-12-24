import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// The plate heat map, against the real engine: four wells of a made-up
// plate, coloured by a count, by a frequency of a gate, and by a median.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "heatmap");
const workspace = join(folder, "Plate test.flowgo");

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

const well = (page: Page, name: string) => page.getByRole("gridcell", { name: new RegExp(`^${name}:`) });

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("a plate is coloured by a statistic of a population, well by well", async ({ page }) => {
  mkdirSync(folder, { recursive: true });
  // The files name no well, so the start of each name stands for it.
  const files: [string, number][] = [
    ["A01-one.fcs", 20000],
    ["A02-two.fcs", 12000],
    ["B01-three.fcs", 8000],
    ["H12-four.fcs", 5000],
  ];
  files.forEach(([name, events], index) => writeSyntheticFcs(join(folder, name), events, 21 + index));
  // A workspace of its own, whatever the tests before left open.
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: files.map(([name]) => join(folder, name)) });
  const samples = await engine<{ id: number; name: string }[]>(page, "samples.list");
  const id = (name: string) => samples.find((sample) => sample.name === name)?.id as number;
  // Three of the four wells get the gate; H12 does not.
  await engine(page, "gates.add", {
    sample: id("A01-one.fcs"),
    name: "Cells",
    gate: { type: "polygon", x: 0, y: 1, vertices: [[30000, 5000], [100000, 5000], [100000, 60000], [30000, 60000]] },
  });
  await engine(page, "gates.copy", { from: id("A01-one.fcs"), to: [id("A02-two.fcs"), id("B01-three.fcs")] });
  await page.goto("/");

  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "Heat map", exact: true }).click();
  const plate = page.getByRole("grid");
  await expect(plate).toHaveAttribute("aria-busy", "false");

  // Counts of all events: every sample in its well, the rest of the plate empty.
  await expect(well(page, "A1")).toHaveAccessibleName("A1: 20,000");
  await expect(well(page, "A2")).toHaveAccessibleName("A2: 12,000");
  await expect(well(page, "B1")).toHaveAccessibleName("B1: 8,000");
  await expect(well(page, "H12")).toHaveAccessibleName("H12: 5,000");
  await expect(well(page, "C3")).toHaveAccessibleName("C3: no sample");
  await expect(page.getByRole("gridcell")).toHaveCount(96);
  await expect(page.locator(".heat-low")).toHaveText("5,000");
  await expect(page.locator(".heat-high")).toHaveText("20,000");
  // The fullest well is at the far end of the scale from the emptiest.
  const fill = (name: string) => well(page, name).evaluate((element) => getComputedStyle(element).backgroundColor);
  expect(await fill("A1")).not.toBe(await fill("H12"));

  // The colours are a choice: another scheme repaints the wells, Reverse
  // swaps its ends, and both are still chosen after the window is reloaded.
  const before = await fill("A1");
  await page.getByLabel("Colors").selectOption({ label: "Viridis" });
  const [most, least] = [await fill("A1"), await fill("H12")];
  expect(most).not.toBe(before);
  await page.getByLabel("Reverse").check();
  expect(await fill("A1")).toBe(least);
  expect(await fill("H12")).toBe(most);
  await page.reload();
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "Heat map", exact: true }).click();
  await expect(plate).toHaveAttribute("aria-busy", "false");
  await expect(page.getByLabel("Colors")).toHaveValue("viridis");
  await expect(page.getByLabel("Reverse")).toBeChecked();
  expect(await fill("A1")).toBe(least);
  await page.getByLabel("Reverse").uncheck();
  expect(await fill("A1")).toBe(most);

  // The frequency of the gate: the engine's own number, and no value where the gate is missing.
  await page.getByLabel("Population").selectOption({ label: "Cells" });
  await page.getByLabel("Statistic").selectOption("freq_total");
  await expect(plate).toHaveAttribute("aria-busy", "false");
  const tree = await engine<{ populations: { name: string; of_total: number }[] }>(page, "gates.tree", { sample: id("A01-one.fcs") });
  const share = tree.populations[0]?.of_total as number;
  expect(share).toBeGreaterThan(1);
  await expect(well(page, "A1")).toHaveAccessibleName(`A1: ${share.toFixed(1)}%`);
  await expect(well(page, "H12")).toHaveAccessibleName("H12: –");
  await expect(page.getByText("1 sample has no value.")).toBeVisible();

  // A statistic of a parameter asks which one.
  await page.getByLabel("Statistic").selectOption("median");
  await expect(page.getByLabel("Parameter")).toBeVisible();
  await page.getByLabel("Parameter").selectOption("R670-A");
  await expect(plate).toHaveAttribute("aria-busy", "false");
  await expect(plate).toHaveAccessibleName("Median of R670-A, Cells");
  await expect(well(page, "A2")).not.toHaveAccessibleName("A2: –");

  // Saved as a picture, in the format of the file's name.
  page.once("dialog", (dialog) => {
    expect(dialog.defaultValue()).toBe("Heat map Median of R670-A Cells.png");
    void dialog.accept(join(folder, "Heat.png"));
  });
  await page.getByRole("button", { name: "Save picture…" }).click();
  const toast = page.locator(".toast", { hasText: "Saved the heat map as a picture." });
  await toast.getByText("Details").click();
  await expect(toast).toContainText("1 well has no value.");
  expect(readFileSync(join(folder, "Heat.png")).subarray(1, 4).toString("latin1")).toBe("PNG");
  page.once("dialog", (dialog) => void dialog.accept(join(folder, "Heat.svg")));
  await page.getByRole("button", { name: "Save picture…" }).click();
  await expect.poll(() => existsSync(join(folder, "Heat.svg"))).toBe(true);
  // The wells wear the colours chosen on the screen: Viridis ends in yellow.
  expect(readFileSync(join(folder, "Heat.svg"), "utf8")).toContain("#fde725");

  // A click shows the well; a double click opens its sample.
  await well(page, "B1").click();
  await expect(page.locator(".heat-picked")).toContainText("B01-three.fcs");
  await well(page, "A2").dblclick();
  const rows = page.getByRole("listbox", { name: "Sample list" }).getByRole("option");
  await expect(rows.filter({ hasText: "A02-two.fcs" })).toHaveAttribute("aria-selected", "true");

  await engine(page, "workspace.close");
});
