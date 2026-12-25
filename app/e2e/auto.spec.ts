// Automatic gates, in a browser against the real engine: the outline under
// the pointer, and a plate gated sample by sample. The samples are made up
// here (synthetic.ts); the workspace is this file's own and is closed at
// the end, so the other browser tests find the test host as they expect it.

import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { type APIRequestContext, expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "auto");
const workspace = join(scratch, "Auto gates.flowgo");

interface Population {
  id: number;
  name: string;
  parent: number | null;
  kind: string;
  count: number | null;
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

let ids: number[] = [];

async function tree(page: Page, sample: number): Promise<Population[]> {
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

test.describe.configure({ mode: "serial" });

test.beforeAll(async ({ request }) => {
  mkdirSync(folder, { recursive: true });
  writeSyntheticFcs(join(folder, "Well A1.fcs"), 20_000, 3);
  writeSyntheticFcs(join(folder, "Well A2.fcs"), 12_000, 5);
  writeSyntheticFcs(join(folder, "Well A3.fcs"), 8_000, 9);
  if ((await engine<{ open: boolean }>(request, "workspace.state")).open) await engine(request, "workspace.close");
  await engine(request, "workspace.create", { path: workspace });
  await engine(request, "samples.add", { paths: [folder] });
  ids = (await engine<{ id: number }[]>(request, "samples.list")).map((sample) => sample.id);
  expect(ids).toHaveLength(3);
});

test.afterAll(async ({ request }) => {
  if ((await engine<{ open: boolean }>(request, "workspace.state")).open) await engine(request, "workspace.close");
});

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
  await page.goto("/");
  await page.getByRole("option", { name: /Well A1/ }).click();
  await expect(painted(page)).toHaveAttribute("data-painted", /\|/);
});

test("shows the outline of the population under the pointer and keeps it on a click", async ({ page }) => {
  const at = await plotPoint(page);
  await page.getByRole("radio", { name: "Auto gate", exact: true }).click();

  // The small cells are the cloud around FSC-A 62,000 and SSC-A 30,000.
  await page.mouse.move(...at(0.2, 0.1));
  await page.mouse.move(...at(0.275, 0.14), { steps: 4 });
  const offered = page.getByTestId("auto-candidate");
  await expect(offered).toContainText("Click to keep");
  // Nothing is stored by pointing.
  expect(await tree(page, ids[0] ?? 0)).toEqual([]);

  // Further from the middle the outline is wider.
  const held = async () => Number(((await offered.textContent()) ?? "").match(/keep: ([\d,]+) of/)?.[1]?.replaceAll(",", ""));
  const tight = await held();
  await page.mouse.move(...at(0.3, 0.165), { steps: 4 });
  await expect.poll(held).toBeGreaterThan(tight);

  // The last answer for where the pointer rests is the one that is kept.
  await page.waitForTimeout(400);
  const wide = await held();
  await page.mouse.click(...at(0.3, 0.165));
  await expect(page.getByLabel("Gate name")).toBeFocused();
  await page.getByLabel("Gate name").fill("Small cells");
  await page.getByRole("button", { name: "Add gate" }).click();
  await expect(overlay(page)).toHaveAttribute("data-gates", "1");
  await expect(page.getByRole("radio", { name: "Select" })).toBeChecked();

  const [gate] = await tree(page, ids[0] ?? 0);
  expect(gate?.name).toBe("Small cells");
  expect(gate?.kind).toBe("polygon");
  // The gate holds what the outline said it would: part of the cloud that
  // is 55% of the 20,000 events.
  expect(gate?.count).toBe(wide);
  expect(wide).toBeGreaterThan(4000);
  expect(wide).toBeLessThan(11500);

  // The point it was drawn from is kept with it.
  await page.getByRole("treeitem", { name: /Small cells/ }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Why the gate is here" }).click();
  const why = page.getByRole("dialog", { name: "The math" });
  await expect(why.getByRole("heading", { name: "Why Small cells is where it is" })).toBeVisible();
  await expect(why).toContainText("through the point that was clicked");
});

test("gates every sample of the plate with gates of its own, as one step", async ({ page }) => {
  await page.getByRole("button", { name: "Auto gate plate" }).click();
  const box = page.getByRole("form", { name: "Auto gate plate" });
  // Scatter is found by name; nothing says which parameter is a viability dye.
  await expect(box.getByLabel("Cells X parameter", { exact: true })).toHaveValue("0");
  await expect(box.getByLabel("Cells Y parameter", { exact: true })).toHaveValue("1");
  await expect(box.getByLabel("Single Cells Y parameter")).toHaveValue("2");
  await expect(box.getByRole("checkbox", { name: "Live", exact: true })).not.toBeChecked();
  await box.getByRole("button", { name: "Auto gate 3 samples" }).click();
  await expect(page.getByText("Auto gated 3 samples.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", /Auto gate 3 samples/);

  const outlines: string[] = [];
  for (const [index, id] of ids.entries()) {
    const populations = (await tree(page, id)).filter((population) => population.name !== "Small cells");
    expect(populations.map((population) => population.name)).toEqual(["Cells", "Single Cells"]);
    const [cells, single] = populations;
    expect(single?.parent).toBe(cells?.id);
    const events = [20_000, 12_000, 8_000][index] ?? 0;
    // The largest cloud is 55% of each file, and nearly all of it is single.
    expect(cells?.count ?? 0).toBeGreaterThan(0.4 * events);
    expect(cells?.count ?? 0).toBeLessThan(0.62 * events);
    expect(single?.count ?? 0).toBeGreaterThan(0.85 * (cells?.count ?? 0));
    expect(populations.every((population) => (population as { auto?: boolean }).auto)).toBe(true);
    outlines.push(JSON.stringify((cells as unknown as { gate: unknown }).gate));
  }
  // Any of them says why it is where it is.
  await page.getByRole("treeitem", { name: /Single Cells/ }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Why the gate is here" }).click();
  const why = page.getByRole("dialog", { name: "The math" });
  await expect(why).toContainText("not stretched to take in doublets");
  await expect(why).toContainText("The 3 samples gated together settled which cluster to outline.");
  await why.getByRole("button", { name: "Close the math" }).click();
  // Each sample has an outline of its own.
  expect(new Set(outlines).size).toBe(3);

  // One undo takes them all away again.
  const usual = (await tree(page, ids[1] ?? 0)).find((population) => population.name === "Cells")?.count ?? 0;
  await page.getByRole("button", { name: "Undo" }).click();
  for (const id of ids) {
    expect((await tree(page, id)).filter((population) => population.name !== "Small cells")).toEqual([]);
  }

  // Tighter outlines keep fewer events.
  await page.getByRole("button", { name: "Auto gate plate" }).click();
  await expect(box.getByLabel("Outlines")).toHaveValue("usual");
  await box.getByLabel("Outlines").selectOption("Tight");
  await expect(box.getByText("Keeps only the dense middle of each cluster.")).toBeVisible();
  await box.getByRole("button", { name: "Auto gate 3 samples" }).click();
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", /Auto gate 3 samples/);
  const tight = (await tree(page, ids[1] ?? 0)).find((population) => population.name === "Cells")?.count ?? 0;
  expect(tight).toBeGreaterThan(0.5 * usual);
  expect(tight).toBeLessThan(usual);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect.poll(async () => (await tree(page, ids[1] ?? 0)).length).toBe(0);
});

/** Gates the plate with CD3 taken for a viability dye. Most of the cells carry it. */
async function gateOnCd3(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Auto gate plate" }).click();
  const box = page.getByRole("form", { name: "Auto gate plate" });
  await box.getByRole("checkbox", { name: "Live", exact: true }).check();
  await box.getByLabel("Live X parameter").selectOption("3");
  await box.getByLabel("Live Y parameter").selectOption("1");
  await box.getByRole("button", { name: "Auto gate 3 samples" }).click();
}

test("says once that most cells of all samples took up the dye", async ({ page }) => {
  await gateOnCd3(page);
  await expect(page.getByText("Auto gated 3 samples.")).toBeVisible();
  // The note is there after the message is gone, and after the page is opened again.
  await page.reload();
  await expect(page.getByRole("button", { name: /worth a look/ })).toHaveCount(0);
  const notes = page.locator(".live-notes");
  await notes.getByText("Live gate: 1 note").click();
  await expect(notes).toContainText("Most cells of these samples took up the dye and count as dead.");
  await notes.getByRole("button", { name: "Select the 3 samples" }).click();
  await expect(page.getByText("3 samples selected")).toBeVisible();
  if (process.env.FLOWGO_SHOTS) await page.screenshot({ path: join(process.env.FLOWGO_SHOTS, "live-notes.png") });
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(notes).toHaveCount(0);
});

test("lists the samples worth a look, those whose gate changes the results most first", async ({ page }) => {
  // With too few samples of a cell line to speak of the line, each live gate is marked.
  await engine(page.request, "platemap.apply", { text: "File name\tCell line\nWell A1.fcs\tLine A\nWell A2.fcs\tLine B\nWell A3.fcs\tLine C\n" });
  await page.reload();
  await page.getByRole("option", { name: /Well A1/ }).click();
  await expect(painted(page)).toHaveAttribute("data-painted", /\|/);
  await gateOnCd3(page);
  await expect(page.getByText("Auto gated 3 samples. 3 are worth a look.")).toBeVisible();

  // The list is there after the message is gone, and after the page is opened again.
  await page.reload();
  const bar = page.getByRole("button", { name: /worth a look/ });
  await expect(bar).toHaveText(/3 worth a look/);
  await bar.click();
  const list = page.getByRole("listbox", { name: "Sample list" });
  await expect(list.getByRole("option")).toHaveCount(3);
  const change = async () =>
    (await list.locator(".col-events").allTextContents()).map((text) => (text.endsWith("%") ? Number.parseFloat(text) : Number.NaN));
  await expect.poll(async () => (await change()).every(Number.isFinite)).toBe(true);
  const changes = await change();
  expect(changes).toEqual([...changes].sort((a, b) => b - a));

  // A click shows the marked gate in the plot it was placed on, with the reason, and N goes on to the next.
  await list.getByRole("option").first().click();
  await expect(page.getByRole("treeitem", { name: /Live/ })).toHaveAttribute("aria-selected", "true");
  await expect(overlay(page)).toHaveAttribute("data-gates", "1");
  const why = page.locator(".doubt-why");
  await expect(why).toContainText(/Live\. .*Median of CD[48] .* in Live: .* with this gate, .* without it\./);
  await page.keyboard.press("n");
  await expect(list.getByRole("option").nth(1)).toHaveAttribute("aria-selected", "true");
  await why.getByRole("button", { name: "Why the gate is here" }).click();
  const math = page.getByRole("dialog", { name: "The math" });
  await expect(math).toContainText("Leaving the gate out and keeping the others moves the median");
  await math.getByRole("button", { name: "Close the math" }).click();

  // An undo takes the marks away with the gates.
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(page.getByText("No automatic gate here is marked any more.")).toBeVisible();
  await bar.click();
  await expect(list.getByRole("option")).toHaveCount(3);
  await expect(bar).toHaveCount(0);
  await engine(page.request, "history.undo");
});

test("fits the live gate within each cell line of the plate map", async ({ page }) => {
  const box = page.getByRole("form", { name: "Auto gate plate" });
  const open = async () => {
    await page.getByRole("button", { name: "Auto gate plate" }).click();
    await box.getByRole("checkbox", { name: "Live", exact: true }).check();
    await box.getByLabel("Live X parameter").selectOption("3");
    await box.getByLabel("Live Y parameter").selectOption("1");
  };

  // Nothing says what the wells hold: the box asks, and leads to the plate map.
  await open();
  await expect(box).toContainText("say first which well holds which");
  await box.getByRole("button", { name: "Plate map…" }).click();
  await expect(box).toHaveCount(0);
  await expect(page.getByRole("dialog", { name: /plate map/i })).toBeVisible();
  const text = "File name\tCell line\tDonor\nWell A1.fcs\tLine A\t1\nWell A2.fcs\tLine A\t2\nWell A3.fcs\tLine B\t2\n";
  await engine(page.request, "platemap.apply", { text });
  await page.reload();
  await page.getByRole("option", { name: /Well A1/ }).click();
  await expect(painted(page)).toHaveAttribute("data-painted", /\|/);

  // The column is found by its name, and the person can take another or none.
  await open();
  const lines = box.getByLabel("Live line");
  await expect(lines).toHaveValue("Cell line");
  await expect(lines.getByRole("option")).toHaveText(["The same for all", "By Cell line (2)", "By Donor (2)"]);
  if (process.env.FLOWGO_SHOTS) await box.screenshot({ path: join(process.env.FLOWGO_SHOTS, "auto-plate.png") });
  await box.getByRole("button", { name: "Auto gate 3 samples" }).click();
  await expect(page.getByText(/Auto gated 3 samples\./)).toBeVisible();
  await page.getByRole("button", { name: "Details" }).click();
  await expect(page.getByText(/The live gate has a line of its own for \d of 2 cell lines \(Cell line\)\./)).toBeVisible();
  await page.getByRole("button", { name: "Undo" }).click();

  await open();
  await lines.selectOption("The same for all");
  await expect(box).toContainText("One line can be far off for some.");
  const asked = page.waitForRequest((request) => request.url().endsWith("/api/call") && (request.postData() ?? "").includes("gates.auto.plate"));
  await box.getByRole("button", { name: "Auto gate 3 samples" }).click();
  expect((await asked).postDataJSON().args.cell_lines).toBe("");
});
