// Plot types, axis scales and gates, in a browser against the real engine.
// The samples are made up here (synthetic.ts); the workspace is this file's
// own and is closed at the end, so the other browser tests find the test
// host as they expect it.

import { mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { type APIRequestContext, expect, type Page, test } from "@playwright/test";
import { axisTitle, openScale, pickAxis } from "./axes";
import { PARAMETERS, writeSyntheticFcs } from "./synthetic";

// A public sample with eleven parameters, enough for a list that is searched.
const FORTESSA = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../crates/flowgo-fcs/tests/data/public/fortessa_fcs3.0_float_be.fcs",
);

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "plots");
const workspace = join(scratch, "Plots and gates.flowgo");

interface Span {
  min: number | null;
  max: number | null;
}
interface Population {
  id: number;
  name: string;
  parent: number | null;
  kind: string;
  count: number | null;
  gate: { type: string; x_range?: Span; y_range?: Span; range?: Span; vertices?: [number, number][]; distance?: number } | null;
}

/** Runs an engine command through the test host, as the interface does. */
async function engine<T>(request: APIRequestContext, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await request.post("/api/call", {
    headers: { "content-type": "application/json", "x-flowgo-dev": "1" },
    data: { command, args },
  });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "failed"}`);
  return reply.value as T;
}

let small = 0;
let large = 0;

async function tree(page: Page, sample = small): Promise<Population[]> {
  return (await engine<{ populations: Population[] }>(page.request, "gates.tree", { sample })).populations;
}

const painted = (page: Page) => page.locator("canvas[data-painted]");
const overlay = (page: Page) => page.locator(".plot-overlay");

/** From a position in the plot (0 to 1 along each axis, y upward) to a point of the page. */
async function plotPoint(page: Page): Promise<(fx: number, fy: number) => [number, number]> {
  const box = await overlay(page).boundingBox();
  const rect = (await overlay(page).getAttribute("data-rect"))?.split(",").map(Number);
  if (box === null || rect === undefined) throw new Error("The plot has no size.");
  const [left = 0, top = 0, width = 1, height = 1] = rect;
  return (fx, fy) => [box.x + left + fx * width, box.y + top + (1 - fy) * height];
}

async function drag(page: Page, from: [number, number], to: [number, number]): Promise<void> {
  await page.mouse.move(from[0], from[1]);
  await page.mouse.down();
  await page.mouse.move((from[0] + to[0]) / 2, (from[1] + to[1]) / 2, { steps: 3 });
  await page.mouse.move(to[0], to[1], { steps: 3 });
  await page.mouse.up();
}

async function nameGate(page: Page, name: string): Promise<void> {
  await expect(page.getByLabel("Gate name")).toBeFocused();
  await page.getByLabel("Gate name").fill(name);
  await page.getByRole("button", { name: "Add gate" }).click();
  await expect(page.getByLabel("Gate name")).toBeHidden();
}

/** The colours of the plot's data: the ramp is teal, axes and text are grey. */
async function dataColours(page: Page): Promise<{ pixels: number; colours: number }> {
  return page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>("canvas[data-painted]");
    const context = canvas?.getContext("2d");
    if (!canvas || !context) return { pixels: -1, colours: -1 };
    const { data } = context.getImageData(0, 0, canvas.width, canvas.height);
    const seen = new Set<number>();
    let pixels = 0;
    for (let i = 0; i < data.length; i += 4) {
      const [r = 0, g = 0, b = 0] = [data[i], data[i + 1], data[i + 2]];
      if (g - r <= 25) continue;
      pixels++;
      seen.add((r << 16) | (g << 8) | b);
    }
    return { pixels, colours: seen.size };
  });
}

/** Waits until the plot shows the workspace as the engine has it now. */
async function redrawn(page: Page): Promise<void> {
  const { revision } = await engine<{ revision: number }>(page.request, "workspace.state");
  await expect(painted(page)).toHaveAttribute("data-revision", String(revision));
}

async function showSample(page: Page, name: RegExp): Promise<void> {
  await page.getByRole("option", { name }).click();
  await expect(painted(page)).toHaveAttribute("data-painted", /\|/);
}

async function chooseAxes(page: Page, x: string, y: string): Promise<void> {
  await pickAxis(page, "X", x);
  await pickAxis(page, "Y", y);
  await expect(painted(page)).toHaveAttribute("data-painted", `${x}|${y}`);
}

test.describe.configure({ mode: "serial" });

test.beforeAll(async ({ request }) => {
  mkdirSync(folder, { recursive: true });
  writeSyntheticFcs(join(folder, "Synthetic 20K.fcs"), 20_000, 7);
  writeSyntheticFcs(join(folder, "Synthetic 1M.fcs"), 1_000_000, 11);
  if ((await engine<{ open: boolean }>(request, "workspace.state")).open) await engine(request, "workspace.close");
  await engine(request, "workspace.create", { path: workspace });
  await engine(request, "samples.add", { paths: [folder] });
  const samples = await engine<{ id: number; name: string }[]>(request, "samples.list");
  small = samples.find((sample) => sample.name.includes("20K"))?.id ?? 0;
  large = samples.find((sample) => sample.name.includes("1M"))?.id ?? 0;
  expect(small).toBeGreaterThan(0);
  expect(large).toBeGreaterThan(0);
});

test.afterAll(async ({ request }) => {
  if ((await engine<{ open: boolean }>(request, "workspace.state")).open) await engine(request, "workspace.close");
});

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
  await page.goto("/");
  await showSample(page, /Synthetic 20K/);
});

test("draws dot, density and contour plots from one frame, and a histogram", async ({ page }) => {
  let frames = 0;
  page.on("request", (request) => {
    if (request.url().endsWith("/api/call") && (request.postData() ?? "").includes('"plot.frame"')) frames++;
  });
  await expect(painted(page)).toHaveAttribute("data-kind", "density");
  const density = await dataColours(page);
  expect(density.pixels).toBeGreaterThan(2000);
  expect(density.colours).toBeGreaterThan(20);

  // A dot plot is the same bins in one colour.
  await page.getByLabel("Plot type").selectOption("dot");
  await expect(painted(page)).toHaveAttribute("data-kind", "dot");
  const dots = await dataColours(page);
  expect(dots.colours).toBe(1);
  expect(dots.pixels).toBeGreaterThan(density.pixels * 0.9);
  expect(dots.pixels).toBeLessThan(density.pixels * 1.1);

  await page.getByLabel("Plot type").selectOption("contour");
  await expect(painted(page)).toHaveAttribute("data-kind", "contour");
  expect((await dataColours(page)).colours).toBeGreaterThan(5);
  await page.getByLabel("Plot type").selectOption("density");
  await expect(painted(page)).toHaveAttribute("data-kind", "density");
  // None of that asked the engine for anything.
  expect(frames).toBe(0);

  // A histogram is the engine's row of bins for the x parameter.
  await page.getByLabel("Plot type").selectOption("histogram");
  await expect(painted(page)).toHaveAttribute("data-kind", "histogram");
  await expect(painted(page)).toHaveAttribute("data-painted", "FSC-A|");
  expect(frames).toBe(1);
  expect((await dataColours(page)).pixels).toBeGreaterThan(2000);
  await expect(page.locator(".plot-foot")).toContainText(/20,000 events · FSC-A linear$/);
  const counted = await painted(page).screenshot();
  await axisTitle(page, "Y").click();
  await page.getByRole("option", { name: "% of peak" }).click();
  await page.mouse.move(4, 4);
  await expect.poll(async () => (await painted(page).screenshot()).equals(counted)).toBe(false);
  expect(frames).toBe(1);

  // Only the range tool draws on a histogram.
  await expect(page.getByRole("radio", { name: "Range gate" })).toBeEnabled();
  await expect(page.getByRole("radio", { name: "Polygon gate" })).toBeDisabled();
  const at = await plotPoint(page);
  await page.mouse.move(...at(0.24, 0.5));
  await expect(page.getByTestId("probe")).toContainText(/^FSC-A [\d,]+ · [\d,]+ events? in this bin$/);
});

type Settings = Record<string, number | string>;

/** A parameter of a sample with its scale, as the engine lists it. */
async function scaleOf(page: Page, sample: number, name: string) {
  const rows = await engine<{ index: number; name: string; scale: Settings; stored: boolean }[]>(page.request, "scales.list", { sample });
  return rows.find((row) => row.name === name);
}

test("changes an axis scale for this sample or for all of them", async ({ page }) => {
  await openScale(page, "X");
  const editor = page.getByRole("form", { name: "X axis scale" });
  await expect(editor).toBeVisible();
  await expect(editor.getByLabel("Scale", { exact: true })).toHaveValue("linear");
  await editor.getByLabel("Maximum").fill("150000");
  await editor.getByRole("button", { name: "Apply" }).click();
  await expect.poll(async () => (await scaleOf(page, small, "FSC-A"))?.scale.max).toBe(150000);
  await redrawn(page);
  expect((await scaleOf(page, large, "FSC-A"))?.scale.max).not.toBe(150000);
  await expect(page.getByRole("button", { name: "Undo" })).toBeEnabled();

  // Picking another kind of scale is enough: it is fitted to the events
  // and applied, on this sample.
  await editor.getByLabel("Scale", { exact: true }).selectOption("biex");
  await expect(editor.getByRole("status")).toHaveText("Fitted to the events shown.");
  await expect(page.locator(".plot-foot")).toContainText("FSC-A biexponential");
  expect((await scaleOf(page, small, "FSC-A"))?.scale).toMatchObject({ type: "biex", neg: 0 });
  expect((await scaleOf(page, large, "FSC-A"))?.scale.type).toBe("linear");

  // The fitted settings are there to change by hand, for every sample.
  await editor.getByLabel("Positive decades").fill("4");
  await expect(editor.getByRole("status")).toHaveText("");
  await editor.getByLabel("All samples").check();
  await editor.getByRole("button", { name: "Apply" }).click();
  await expect.poll(async () => (await scaleOf(page, large, "FSC-A"))?.scale.type).toBe("biex");
  await redrawn(page);
  const byHand = (await scaleOf(page, small, "FSC-A"))?.scale;
  expect(byHand).toMatchObject({ type: "biex", pos: 4 });
  expect((await scaleOf(page, large, "FSC-A"))?.scale).toEqual(byHand);

  // A setting that is not a number is refused before it reaches the engine.
  await editor.getByLabel("Positive decades").fill("");
  await editor.getByRole("button", { name: "Apply" }).click();
  await expect(editor.getByRole("alert")).toContainText("Positive decades needs a number");

  // Back to FlowGo's own scale for the parameter, everywhere.
  await editor.getByRole("button", { name: "Default" }).click();
  await expect(page.locator(".plot-foot")).toContainText("FSC-A linear");
  expect((await scaleOf(page, large, "FSC-A"))?.scale.type).toBe("linear");
  await editor.getByRole("button", { name: "Close" }).click();
  await expect(editor).toBeHidden();
});

test("fits an axis scale to the events shown, with Auto scale or by picking a kind", async ({ page }) => {
  await chooseAxes(page, "B530-A", "SSC-A");
  const parameter = PARAMETERS.findIndex((entry) => entry.name === "B530-A");
  const fit = (type: string, population: number | null = null) =>
    engine<Settings>(page.request, "scales.fit", { sample: small, parameter, type, population });
  // Until it is fitted the axis covers the detector's range, far above the events.
  expect(await scaleOf(page, small, "B530-A")).toMatchObject({ stored: false, scale: { type: "biex", max_range: 262144 } });

  await openScale(page, "X");
  const editor = page.getByRole("form", { name: "X axis scale" });
  await editor.getByRole("button", { name: "Auto scale" }).click();
  await expect(editor.getByRole("status")).toHaveText("Fitted to the events shown.");
  const biex = await fit("biex");
  expect(biex.max_range).toBeLessThan(100_000);
  expect(biex.width_basis).toBeLessThan(-3.16);
  await expect.poll(async () => (await scaleOf(page, small, "B530-A"))?.scale).toEqual(biex);
  await redrawn(page);
  await expect(editor.getByLabel("Top of scale")).toHaveValue(String(biex.max_range));
  expect((await scaleOf(page, large, "B530-A"))?.stored).toBe(false);

  // Another kind of scale is fitted as it is picked.
  await editor.getByLabel("Scale", { exact: true }).selectOption("log");
  await expect(page.locator(".plot-foot")).toContainText("B530-A log");
  const log = await fit("log");
  expect(Number.isInteger(log.decades)).toBe(true);
  expect((await scaleOf(page, small, "B530-A"))?.scale).toEqual(log);
  await editor.getByLabel("Scale", { exact: true }).selectOption("linear");
  await expect(page.locator(".plot-foot")).toContainText("B530-A linear");
  expect((await scaleOf(page, small, "B530-A"))?.scale).toEqual(await fit("linear"));

  // Each fit is one step of undo.
  for (const before of [log, biex]) {
    await page.getByRole("button", { name: "Undo" }).click();
    await expect.poll(async () => (await scaleOf(page, small, "B530-A"))?.scale).toEqual(before);
  }
  await page.getByRole("button", { name: "Undo" }).click();
  await expect.poll(async () => (await scaleOf(page, small, "B530-A"))?.stored).toBe(false);
  await axisTitle(page, "X").click();
  await expect(page.getByRole("button", { name: "X axis scale" })).toContainText("biexponential");
});

test("changes what an axis shows from its title on the plot", async ({ page }) => {
  const title = (side: "X" | "Y") => axisTitle(page, side);
  await expect(title("X")).toHaveText(/^FSC-A/);
  await expect(title("Y")).toHaveText(/^SSC-A/);

  // A click on the title lists the stains first, by name, then scatter, with
  // the one shown marked. The heights and widths are folded.
  await title("X").click();
  const list = page.getByRole("listbox", { name: "X axis parameter" });
  await expect(list.getByRole("option")).toHaveText(["CD3 FITC B530-A", "CD4 APC R670-A", "CD8 BV421 V450-A", "FSC-A", "SSC-A"]);
  await expect(list.getByRole("option", { selected: true })).toHaveText("FSC-A");
  const heights = list.getByRole("button", { name: "Height and width (-H, -W)" });
  await expect(heights).toHaveAttribute("aria-expanded", "false");
  await heights.click();
  await expect(list.getByRole("option")).toHaveCount(PARAMETERS.length);
  await list.getByRole("option", { name: "CD3 FITC" }).click();
  await expect(list).toBeHidden();
  await expect(painted(page)).toHaveAttribute("data-painted", "B530-A|SSC-A");
  await expect(title("X")).toHaveText(/^B530-A · CD3 FITC/);

  // The keys work in the list and open a folded section, and the title,
  // Escape and a click elsewhere close it.
  await title("Y").click();
  const other = page.getByRole("listbox", { name: "Y axis parameter" });
  await expect(page.getByRole("combobox", { name: "Find Y axis parameter" })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(other.getByRole("option")).toHaveCount(PARAMETERS.length);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(painted(page)).toHaveAttribute("data-painted", "B530-A|FSC-H");
  // The section that holds the parameter shown is open.
  await title("Y").click();
  await expect(other.getByRole("option", { selected: true })).toHaveText("FSC-H");
  await page.keyboard.press("Escape");
  await expect(other).toBeHidden();
  await expect(title("Y")).toBeFocused();
  await title("Y").click();
  await expect(other).toBeVisible();
  await title("Y").click();
  await expect(other).toBeHidden();
  await title("X").click();
  await expect(list).toBeVisible();
  await page.locator(".plot-title").click();
  await expect(list).toBeHidden();
  await expect(painted(page)).toHaveAttribute("data-painted", "B530-A|FSC-H");

  // Under a histogram the y title lists the two ways to read its height.
  await page.getByLabel("Plot type").selectOption("histogram");
  await expect(title("Y")).toHaveText(/^Count/);
  await title("Y").click();
  await page.getByRole("listbox", { name: "Histogram height" }).getByRole("option", { name: "% of peak" }).click();
  await expect(title("Y")).toHaveText(/^% of peak/);
});

test("the edges beside the plot resize the panels, and stay where they were put", async ({ page }) => {
  const width = async (panel: string) => (await page.locator(panel).boundingBox())?.width ?? 0;
  for (const [panel, label, sign] of [
    [".samples", "Width of the sample list", 1],
    [".inspector", "Width of the gating tree", -1],
  ] as const) {
    const edge = page.getByRole("separator", { name: label });
    const usual = await width(panel);
    const plot = await width(".plot-panel");
    const box = await edge.boundingBox();
    if (box === null) throw new Error("The edge has no place.");
    const from: [number, number] = [box.x + box.width / 2, box.y + 200];
    await drag(page, from, [from[0] + sign * 40, from[1]]);
    await expect.poll(() => width(panel)).toBeCloseTo(usual + 40, 0);
    expect(await width(".plot-panel")).toBeCloseTo(plot - 40, 0);
    // The plot is drawn again at its new size, and the width outlives the page.
    await page.reload();
    await showSample(page, /Synthetic 20K/);
    expect(await width(panel)).toBeCloseTo(usual + 40, 0);
    // The arrow keys move it too, and a double click puts it back.
    await edge.focus();
    await page.keyboard.press(sign === 1 ? "ArrowLeft" : "ArrowRight");
    await expect.poll(() => width(panel)).toBeCloseTo(usual + 24, 0);
    await edge.dblclick();
    await expect.poll(() => width(panel)).toBeCloseTo(usual, 0);
  }
});

test("finds a parameter in a long list by typing part of its name", async ({ page }) => {
  const [added] = (await engine<{ added: number[] }>(page.request, "samples.add", { paths: [FORTESSA] })).added;
  try {
    await page.goto("/");
    await showSample(page, /fortessa/);
    await page.getByRole("button", { name: /^Y axis title: / }).click();
    const find = page.getByRole("combobox", { name: "Find Y axis parameter" });
    const list = page.getByRole("listbox", { name: "Y axis parameter" });
    await expect(find).toBeFocused();
    // This file names no stains, so its detectors are not folded away; FSC-H, SSC-H and the like are.
    await expect(list.getByRole("button", { name: "Height and width (-H, -W)" })).toHaveAttribute("aria-expanded", "false");
    await find.fill("cy5 perc");
    await expect(list.getByRole("option")).toHaveText(["PerCP-Cy5-5-A"]);
    await find.fill("no such");
    await expect(list).toContainText("Nothing matches");
    await find.fill("-h");
    await expect(list.getByRole("option")).toHaveText(["FSC-H", "SSC-H"]);
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(painted(page)).toHaveAttribute("data-painted", "FSC-A|SSC-H");
  } finally {
    await engine(page.request, "samples.remove", { ids: [added] });
  }
});

test("draws a polygon, an ellipse and a rectangle gate and asks for their names", async ({ page }) => {
  const at = await plotPoint(page);

  await page.getByRole("radio", { name: "Polygon gate" }).click();
  const corners: [number, number][] = [
    [0.16, 0.06],
    [0.31, 0.06],
    [0.33, 0.14],
    [0.25, 0.2],
    [0.15, 0.15],
  ];
  for (const corner of corners) await page.mouse.click(...at(...corner));
  await expect(overlay(page)).toHaveAttribute("data-drawing", "yes");
  await page.mouse.dblclick(...at(0.14, 0.1));
  // The name it offers is FlowJo's, and it can be replaced.
  await expect(page.getByLabel("Gate name")).toHaveValue("FSC-A, SSC-A subset");
  await nameGate(page, "Lymphocytes");
  await expect(overlay(page)).toHaveAttribute("data-gates", "1");
  // The tool goes back to the arrow, and the new gate is the picked one.
  await expect(page.getByRole("radio", { name: "Select" })).toBeChecked();
  await expect(overlay(page)).toBeFocused();

  await page.getByRole("radio", { name: "Ellipse gate" }).click();
  await drag(page, at(0.32, 0.2), at(0.56, 0.45));
  await nameGate(page, "Monocytes");
  await expect(overlay(page)).toHaveAttribute("data-gates", "2");

  await page.getByRole("radio", { name: "Rectangle gate" }).click();
  await drag(page, at(0.005, 0.005), at(0.13, 0.12));
  await nameGate(page, "Debris");
  await expect(overlay(page)).toHaveAttribute("data-gates", "3");

  // A drawing that is not named is not kept.
  await page.getByRole("radio", { name: "Rectangle gate" }).click();
  await drag(page, at(0.6, 0.6), at(0.8, 0.8));
  await page.getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByLabel("Gate name")).toBeHidden();

  const populations = await tree(page);
  expect(populations.map((population) => [population.name, population.kind])).toEqual([
    ["Lymphocytes", "polygon"],
    ["Monocytes", "ellipse"],
    ["Debris", "rectangle"],
  ]);
  const count = (name: string) => populations.find((population) => population.name === name)?.count ?? 0;
  // The clouds the file was made with: 55%, 25% and 20% of 20,000 events.
  expect(count("Lymphocytes")).toBeGreaterThan(9000);
  expect(count("Lymphocytes")).toBeLessThan(11500);
  expect(count("Monocytes")).toBeGreaterThan(3500);
  expect(count("Debris")).toBeGreaterThan(3000);
  // The polygon's corners are where they were clicked, in data units.
  const first = populations[0]?.gate?.vertices?.[0];
  expect(first?.[0]).toBeGreaterThan(0.155 * 262144);
  expect(first?.[0]).toBeLessThan(0.165 * 262144);
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", /Debris/);
});

test("picks, moves, reshapes and deletes a gate", async ({ page }) => {
  const at = await plotPoint(page);
  const debris = async () => (await tree(page)).find((population) => population.name === "Debris")?.gate;
  const before = await debris();
  const width = (before?.x_range?.max ?? 0) - (before?.x_range?.min ?? 0);

  // A line of the gate picks it and moves it in one drag.
  await drag(page, at(0.13, 0.06), at(0.23, 0.11));
  await expect.poll(async () => (await debris())?.x_range?.max).toBeGreaterThan((before?.x_range?.max ?? 0) + 0.09 * 262144);
  const moved = await debris();
  expect((moved?.x_range?.max ?? 0) - (moved?.x_range?.min ?? 0)).toBeCloseTo(width, 0);
  expect(moved?.y_range?.min).toBeGreaterThan((before?.y_range?.min ?? 0) + 0.04 * 262144);

  // A corner of the picked gate reshapes it.
  await drag(page, at(0.23, 0.17), at(0.3, 0.3));
  await expect.poll(async () => (await debris())?.y_range?.max).toBeGreaterThan(0.29 * 262144);
  const reshaped = await debris();
  expect(reshaped?.x_range?.max).toBeGreaterThan(0.29 * 262144);
  expect(reshaped?.x_range?.min).toBeCloseTo(moved?.x_range?.min ?? 0, 0);

  // The arrow keys move it a pixel at a time, as one step of undo however many.
  await expect(overlay(page)).toBeFocused();
  const revision = async () => (await engine<{ revision: number }>(page.request, "workspace.state")).revision;
  for (let i = 0; i < 3; i++) await page.keyboard.press("ArrowRight");
  await expect.poll(async () => (await debris())?.x_range?.min).toBeGreaterThan(reshaped?.x_range?.min ?? 0);
  await expect(page.getByRole("button", { name: "Undo" })).toBeEnabled();
  await page.getByRole("button", { name: "Undo" }).click();
  await expect.poll(async () => (await debris())?.x_range?.min).toBeCloseTo(reshaped?.x_range?.min ?? 0, 0);
  expect(await revision()).toBeGreaterThan(0);

  // Delete removes the picked gate; undo brings it back.
  await page.mouse.click(...at(0.2, 0.3));
  await expect(overlay(page)).toHaveAttribute("data-gates", "3");
  await page.keyboard.press("Delete");
  await expect(overlay(page)).toHaveAttribute("data-gates", "2");
  expect((await tree(page)).map((population) => population.name)).toEqual(["Lymphocytes", "Monocytes"]);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(overlay(page)).toHaveAttribute("data-gates", "3");
});

test("looks inside a gate, splits it into quadrants and moves the split", async ({ page }) => {
  let at = await plotPoint(page);
  // Double-click a gate to plot the events inside it.
  await page.mouse.dblclick(...at(0.24, 0.1));
  await page.mouse.move(4, 4); // off the plot, so the line under it says what is shown
  const path = page.getByRole("navigation", { name: "Population shown" });
  await expect(path).toContainText("All events›Lymphocytes");
  await expect(page.locator(".plot-foot")).toContainText(/^(9|10|11),\d{3} events/);
  await expect(overlay(page)).toHaveAttribute("data-gates", "0");

  await chooseAxes(page, "B530-A", "R670-A");
  at = await plotPoint(page);
  await page.getByRole("radio", { name: "Quadrant gate" }).click();
  await page.mouse.click(...at(0.5, 0.5));
  // Four populations, drawn as one gate, named as FlowJo names them.
  await expect(overlay(page)).toHaveAttribute("data-gates", "1");
  const quarters = async () => (await tree(page)).filter((population) => population.name.startsWith("Q"));
  const made = await quarters();
  expect(made.map((population) => population.name.slice(0, 3))).toEqual(["Q1:", "Q2:", "Q3:", "Q4:"]);
  const lymphocytes = (await tree(page)).find((population) => population.name === "Lymphocytes");
  expect(made.every((population) => population.parent === lymphocytes?.id)).toBe(true);
  expect(made.reduce((sum, population) => sum + (population.count ?? 0), 0)).toBe(lymphocytes?.count);
  const split = made[1]?.gate?.x_range?.min ?? 0;

  // Dragging the point where they meet moves all four at once, as one step.
  await drag(page, at(0.5, 0.5), at(0.62, 0.58));
  await expect.poll(async () => (await quarters())[1]?.gate?.x_range?.min).toBeGreaterThan(split);
  const after = await quarters();
  const across = after[1]?.gate?.x_range?.min;
  const up = after[1]?.gate?.y_range?.min;
  expect(after[0]?.gate?.x_range).toMatchObject({ min: null, max: across });
  expect(after[2]?.gate?.y_range).toMatchObject({ min: null, max: up });
  expect(after[3]?.gate?.x_range?.max).toBe(across);
  expect(after[3]?.gate?.y_range?.max).toBe(up);
  expect(after.reduce((sum, population) => sum + (population.count ?? 0), 0)).toBe(lymphocytes?.count);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect.poll(async () => (await quarters())[1]?.gate?.x_range?.min).toBe(split);

  // The path leads back up.
  await path.getByRole("button", { name: "All events" }).click();
  await expect(page.locator(".plot-foot")).toContainText(/^20,000 events/);
});

test("draws a range gate on a histogram and changes its ends", async ({ page }) => {
  await pickAxis(page, "X", "B530-A");
  await page.getByLabel("Plot type").selectOption("histogram");
  await expect(painted(page)).toHaveAttribute("data-painted", "B530-A|");
  const at = await plotPoint(page);
  await page.getByRole("radio", { name: "Range gate" }).click();
  await drag(page, at(0.6, 0.5), at(0.9, 0.55));
  await expect(page.getByLabel("Gate name")).toHaveValue("B530-A subset");
  await nameGate(page, "CD3+");
  await expect(overlay(page)).toHaveAttribute("data-gates", "1");
  const range = async () => (await tree(page)).find((population) => population.name === "CD3+");
  const made = await range();
  expect(made?.kind).toBe("range");
  expect(made?.gate?.range?.max).toBeGreaterThan(made?.gate?.range?.min ?? Number.NaN);
  expect(made?.count).toBeGreaterThan(0);

  // The low end, dragged down the axis, takes in more events.
  await drag(page, at(0.6, 0.9), at(0.3, 0.9));
  await expect.poll(async () => (await range())?.gate?.range?.min).toBeLessThan(made?.gate?.range?.min ?? 0);
  const wider = await range();
  expect(wider?.gate?.range?.max).toBeCloseTo(made?.gate?.range?.max ?? 0, 3);
  expect(wider?.count).toBeGreaterThan(made?.count ?? 0);
});

test("splits a histogram and a dot plot in two with the bisector gate", async ({ page }) => {
  await pickAxis(page, "X", "B530-A");
  await page.getByLabel("Plot type").selectOption("histogram");
  await expect(painted(page)).toHaveAttribute("data-painted", "B530-A|");
  await expect(overlay(page)).toHaveAttribute("data-gates", "1");
  let at = await plotPoint(page);
  const older = new Set((await tree(page)).map((population) => population.id));
  const added = async () => (await tree(page)).filter((population) => !older.has(population.id));
  await page.getByRole("radio", { name: "Bisector gate" }).click();
  await page.mouse.click(...at(0.45, 0.5));
  // Two range gates, drawn as one, that name themselves after the stain.
  await expect(overlay(page)).toHaveAttribute("data-gates", "2");
  const halves = async () => (await added()).filter((population) => population.kind === "range");
  const made = await halves();
  expect(made.map((population) => population.name)).toEqual(["CD3 FITC-", "CD3 FITC+"]);
  expect(made[0]?.gate?.range?.max).toBe(made[1]?.gate?.range?.min);
  expect((made[0]?.count ?? 0) + (made[1]?.count ?? 0)).toBe(20_000);

  // Dragging the line moves both halves, as one step.
  await drag(page, at(0.45, 0.5), at(0.55, 0.5));
  await expect.poll(async () => (await halves())[1]?.gate?.range?.min).toBeGreaterThan(made[1]?.gate?.range?.min ?? 0);
  const moved = await halves();
  expect(moved[0]?.gate?.range?.max).toBe(moved[1]?.gate?.range?.min);
  expect(moved[1]?.count).toBeLessThan(made[1]?.count ?? 0);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect.poll(async () => (await halves())[1]?.gate?.range?.min).toBe(made[1]?.gate?.range?.min);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(overlay(page)).toHaveAttribute("data-gates", "1");

  // On a dot plot, Shift-click splits top from bottom.
  await page.getByLabel("Plot type").selectOption("dot");
  await chooseAxes(page, "B530-A", "R670-A");
  at = await plotPoint(page);
  const before = Number(await overlay(page).getAttribute("data-gates"));
  await page.getByRole("radio", { name: "Bisector gate" }).click();
  await page.keyboard.down("Shift");
  await page.mouse.click(...at(0.5, 0.4));
  await page.keyboard.up("Shift");
  await expect(overlay(page)).toHaveAttribute("data-gates", String(before + 1));
  const across = await added();
  expect(across.map((population) => population.kind)).toEqual(["rectangle", "rectangle"]);
  // The gate's own x is the parameter it splits, R670-A; it is open along B530-A.
  expect(across[0]?.gate?.y_range).toMatchObject({ min: null, max: null });
  expect(across[0]?.gate?.x_range?.max).toBe(across[1]?.gate?.x_range?.min);
  expect((across[0]?.count ?? 0) + (across[1]?.count ?? 0)).toBe(20_000);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(overlay(page)).toHaveAttribute("data-gates", String(before));
});

test("offers a sample's compensated parameters on the axes, and gates on them", async ({ page }) => {
  const compensated = async (): Promise<number> => {
    await axisTitle(page, "X").click();
    await page.getByRole("combobox", { name: "Find X axis parameter" }).fill("comp-");
    const count = await page.getByRole("listbox", { name: "X axis parameter" }).getByRole("option").count();
    await page.keyboard.press("Escape");
    return count;
  };
  expect(await compensated()).toBe(0);

  // A matrix for the small sample only: its results are parameters after the file's own.
  const stains = PARAMETERS.filter((parameter) => parameter.label !== "");
  const detectors = stains.map((parameter) => parameter.name);
  await engine(page.request, "comp.apply", {
    matrix: {
      name: "Browser test matrix",
      spectral: false,
      detectors,
      outputs: stains.map((parameter) => ({ detector: parameter.name, label: parameter.label })),
      values: [1, 0.08, 0, 0.05, 1, 0, 0, 0.02, 1],
    },
    samples: [small],
  });
  // The matrix was given behind the interface's back, so it is told to look again.
  await page.reload();
  await showSample(page, /Synthetic 20K/);
  expect(await compensated()).toBe(stains.length);
  await chooseAxes(page, "Comp-B530-A", "Comp-R670-A");
  await page.mouse.move(4, 4);
  await expect(page.locator(".plot-foot")).toContainText(/^20,000 events · Comp-B530-A biexponential/);
  expect((await dataColours(page)).pixels).toBeGreaterThan(1000);

  // A gate drawn there is on the compensated parameters, and it counts.
  const at = await plotPoint(page);
  await page.getByRole("radio", { name: "Rectangle gate" }).click();
  await drag(page, at(0.55, 0.55), at(0.95, 0.95));
  await expect(page.getByLabel("Gate name")).toHaveValue("Comp-B530-A, Comp-R670-A subset");
  await nameGate(page, "CD3+ CD4+");
  const gate = (await tree(page)).find((population) => population.name === "CD3+ CD4+");
  expect(gate?.kind).toBe("rectangle");
  expect(gate?.count).toBeGreaterThan(1000);

  // A sample without the matrix does not have them: its plot goes back to the usual axes.
  await showSample(page, /Synthetic 1M/);
  await expect(painted(page)).toHaveAttribute("data-painted", "FSC-A|SSC-A");
  expect(await compensated()).toBe(0);
  // And the choice is remembered for the samples that do.
  await showSample(page, /Synthetic 20K/);
  await expect(painted(page)).toHaveAttribute("data-painted", "Comp-B530-A|Comp-R670-A");
});

test("redraws a million events well inside a tenth of a second", async ({ page }, info) => {
  await showSample(page, /Synthetic 1M/);
  await expect(page.locator(".plot-foot")).toContainText("1,000,000 events");
  const body = page.locator(".plot-body");
  const read = async () => ({
    engine: Number(await body.getAttribute("data-frame-ms")),
    paint: Number(await painted(page).getAttribute("data-paint-ms")),
  });
  const lines: string[] = [];
  const paints: number[] = [];

  // New data: another parameter on the y axis is a new frame from the engine and a new picture.
  for (const y of ["FSC-H", "SSC-A", "FSC-H", "SSC-A"]) {
    await chooseAxes(page, "FSC-A", y);
    await expect.poll(async () => (await read()).engine).toBeGreaterThan(0);
    const { engine: fetched, paint } = await read();
    paints.push(paint);
    lines.push(`density of FSC-A against ${y}: engine and transfer ${fetched} ms, paint ${paint} ms`);
  }
  // The other pictures of the same frame.
  for (const kind of ["Dot", "Contour", "Density"] as const) {
    await page.getByLabel("Plot type").selectOption({ label: kind });
    await expect(painted(page)).toHaveAttribute("data-kind", kind.toLowerCase());
    const { paint } = await read();
    paints.push(paint);
    lines.push(`${kind.toLowerCase()}: paint ${paint} ms`);
  }
  await page.getByLabel("Plot type").selectOption("histogram");
  await expect(painted(page)).toHaveAttribute("data-kind", "histogram");
  const histogram = await read();
  paints.push(histogram.paint);
  lines.push(`histogram: engine and transfer ${histogram.engine} ms, paint ${histogram.paint} ms`);

  info.annotations.push({ type: "redraw at 1,000,000 events", description: lines.join("; ") });
  console.log(`Redraw at 1,000,000 events\n  ${lines.join("\n  ")}`);
  // The browser's share of a redraw. The engine's share is measured on a
  // release build (the test host here is a debug build, several times slower).
  expect(Math.max(...paints)).toBeLessThan(100);
});
