import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// The layouts screen, against the real engine: making a layout, putting an
// overlay of two samples on its page, dragging and resizing the plot,
// editing its layers, undo, and exporting the page as a PNG.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "layouts");
const workspace = join(folder, "Layouts test.flowgo");
const exported = join(folder, "Figure 1.png");

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

interface Layer {
  sample: number;
  population?: number | null;
  color: string;
  label?: string | null;
}

interface Layout {
  id: number;
  name: string;
  items: {
    id: number;
    kind: string;
    x: number;
    y: number;
    width: number;
    height: number;
    x_param: string;
    gates?: boolean;
    text?: string;
    color?: string;
    border?: string | null;
    layers: Layer[];
  }[];
}

const stored = (page: Page) => engine<Layout[]>(page, "layouts.list");
/** The first item of the first layout, as the engine has it. */
const plotNow = async (page: Page) => (await stored(page))[0]?.items[0];
const layoutRows = (page: Page) => page.getByRole("listbox", { name: "Layouts" }).getByRole("option");
const plotBox = (page: Page) => page.getByRole("button", { name: /^Plot 1:/ });
const layers = (page: Page) => page.getByRole("list", { name: "Layers" }).getByRole("listitem");
/** The width of the page's picture in pixels, once it has loaded. */
const pictureWidth = (page: Page) => page.locator(".layout-picture").evaluate((image: HTMLImageElement) => (image.complete ? image.naturalWidth : 0));

/** Presses at one point and lets go at another, in steps, the way a hand drags. */
async function drag(page: Page, from: { x: number; y: number }, by: { x: number; y: number }): Promise<void> {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(from.x + by.x / 2, from.y + by.y / 2, { steps: 4 });
  await page.mouse.move(from.x + by.x, from.y + by.y, { steps: 4 });
  await page.mouse.up();
}

test.describe.configure({ mode: "serial" });

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("a new layout takes an overlay of the selected samples, drawn by the engine", async ({ page }) => {
  mkdirSync(folder, { recursive: true });
  writeSyntheticFcs(join(folder, "Layout A.fcs"), 20000, 11);
  writeSyntheticFcs(join(folder, "Layout B.fcs"), 12000, 12);
  // A workspace of its own, whatever the tests before left open.
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [join(folder, "Layout A.fcs"), join(folder, "Layout B.fcs")] });
  const samples = await engine<{ id: number; name: string }[]>(page, "samples.list");
  await engine(page, "gates.add", {
    sample: samples[0]?.id,
    name: "Cells",
    gate: { type: "polygon", x: 0, y: 1, vertices: [[30000, 5000], [100000, 5000], [100000, 60000], [30000, 60000]] },
  });
  await page.goto("/");

  const rows = page.getByRole("listbox", { name: "Sample list" }).getByRole("option");
  await expect(rows).toHaveCount(2);
  await rows.nth(0).click();
  await rows.nth(1).click({ modifiers: ["Control"] });

  await page.getByRole("button", { name: "Layouts", exact: true }).click();
  await expect(page.getByText("No layouts yet")).toBeVisible();
  await page.getByRole("button", { name: "New layout" }).last().click();
  await expect(layoutRows(page)).toHaveCount(1);
  await expect(layoutRows(page).first()).toHaveAttribute("aria-selected", "true");
  await expect(layoutRows(page).first()).toContainText("Layout 1");

  await page.getByRole("button", { name: "Add plot" }).click();
  await expect(plotBox(page)).toHaveAttribute("aria-pressed", "true");
  await expect(layers(page)).toHaveCount(2);
  await expect(layers(page).nth(0)).toContainText("Layout A");
  await expect(layers(page).nth(1)).toContainText("Layout B");
  // The page is the engine's picture, two pixels to the point of a letter page.
  await expect.poll(() => pictureWidth(page)).toBe(1224);
  await expect(page.getByRole("list", { name: "Warnings" })).toHaveCount(0);

  const plot = await plotNow(page);
  expect(plot?.kind).toBe("plot");
  expect(plot?.x_param).toBe("FSC-A");
  expect(plot?.layers.map((layer) => layer.sample)).toEqual(samples.map((row) => row.id));

  // A new plot shows its gates; the check box takes them off and puts them back.
  const gates = page.getByLabel("Show gates and percentages");
  await expect(gates).toBeChecked();
  await gates.click();
  await expect.poll(async () => (await plotNow(page))?.gates === true).toBe(false);
  await gates.click();
  await expect.poll(async () => (await plotNow(page))?.gates).toBe(true);
});

test("a plot is dragged and resized on the page", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Layouts", exact: true }).click();
  await expect(plotBox(page)).toBeVisible();
  const before = await plotNow(page);
  if (!before) throw new Error("The layout has no plot.");

  const box = await plotBox(page).boundingBox();
  if (!box) throw new Error("The plot has no box.");
  // The box on the page is the plot's inner box, a pixel to the point.
  expect(Math.round(box.width)).toBe(before.width);

  await drag(page, { x: box.x + box.width / 2, y: box.y + box.height / 2 }, { x: 60, y: 40 });
  await expect.poll(async () => (await plotNow(page))?.x).toBe(before.x + 60);
  const moved = await plotNow(page);
  expect(moved).toMatchObject({ y: before.y + 40, width: before.width, height: before.height });
  await expect.poll(async () => Math.round((await plotBox(page).boundingBox())?.x ?? 0)).toBe(Math.round(box.x + 60));

  // The corner at the bottom right, pulled in.
  await expect(plotBox(page)).toHaveAttribute("aria-pressed", "true");
  const corner = await page.locator(".layout-handle.se").boundingBox();
  if (!corner) throw new Error("The picked plot has no corners.");
  await drag(page, { x: corner.x + corner.width / 2, y: corner.y + corner.height / 2 }, { x: -36, y: -50 });
  await expect.poll(async () => (await plotNow(page))?.width).toBe(before.width - 36);
  expect(await plotNow(page)).toMatchObject({ x: before.x + 60, y: before.y + 40, height: before.height - 50 });

  // Each was one step: undo takes the resize back, and the page follows.
  await page.getByRole("button", { name: /^Undo/ }).click();
  await expect.poll(async () => (await plotNow(page))?.width).toBe(before.width);
  await expect.poll(async () => Math.round((await plotBox(page).boundingBox())?.width ?? 0)).toBe(before.width);
});

test("the layers of an overlay are edited", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Layouts", exact: true }).click();
  await plotBox(page).click();
  await expect(layers(page)).toHaveCount(2);
  const [first, second] = (await plotNow(page))?.layers ?? [];
  if (!first || !second) throw new Error("The plot has no two layers.");

  await page.getByLabel("Colour of layer 2").fill("#112233");
  await page.getByLabel("Colour of layer 2").blur();
  await expect.poll(async () => (await plotNow(page))?.layers[1]?.color).toBe("#112233");

  await page.getByLabel("Population of layer 1").selectOption({ label: "Cells" });
  await expect.poll(async () => (await plotNow(page))?.layers[0]?.population ?? null).not.toBeNull();

  await page.getByLabel("Legend text of layer 1").fill("Gated cells");
  await page.getByLabel("Legend text of layer 1").press("Enter");
  await expect.poll(async () => (await plotNow(page))?.layers[0]?.label).toBe("Gated cells");

  await page.getByRole("button", { name: "Move layer 2 up" }).click();
  await expect.poll(async () => (await plotNow(page))?.layers.map((layer) => layer.sample)).toEqual([second.sample, first.sample]);
  await expect(layers(page).nth(0)).toContainText("Layout B");

  await page.getByRole("button", { name: "Remove layer 1" }).click();
  await expect(layers(page)).toHaveCount(1);
  await page.getByLabel("Add a layer").selectOption({ label: "Layout B.fcs" });
  await expect(layers(page)).toHaveCount(2);
  const now = (await plotNow(page))?.layers ?? [];
  expect(now.map((layer) => layer.sample)).toEqual([first.sample, second.sample]);
  expect(now[0]).toMatchObject({ label: "Gated cells" });

  await page.getByLabel("X axis parameter").selectOption("B530-A");
  await expect.poll(async () => (await plotNow(page))?.x_param).toBe("B530-A");
  await expect(plotBox(page)).toHaveAccessibleName("Plot 1: B530-A");
  await expect(page.getByRole("list", { name: "Warnings" })).toHaveCount(0);
});

test("a text box is added, filled, resized and coloured as FlowJo draws one, and the page is exported as a PNG", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Layouts", exact: true }).click();
  await page.getByRole("button", { name: "Add text" }).click();
  const textNow = async () => (await stored(page))[0]?.items.find((item) => item.kind === "text");
  // Enter starts a new line of the text; Ctrl+Enter stores it.
  const words = page.getByLabel("Text", { exact: true });
  await words.fill("Figure 1");
  await words.press("Enter");
  await words.pressSequentially("Gated on single cells");
  await words.press("Control+Enter");
  const textBox = page.getByRole("button", { name: /^Text: Figure 1/ });
  await expect(textBox).toBeVisible();
  const made = await textNow();
  if (!made) throw new Error("The layout has no text.");
  // A new text box has a black line around it, as FlowJo's has.
  expect(made).toMatchObject({ text: "Figure 1\nGated on single cells", width: 180, height: 40, border: "#000000" });

  // The box on the page is the box as it is drawn, a pixel to the point. It grew to fit its two lines of 14
  // points, as a text box does in FlowJo: 8 points around the words, and lines 1.42 letter heights high.
  const box = await textBox.boundingBox();
  if (!box) throw new Error("The text has no box.");
  expect([Math.round(box.width), Math.round(box.height)]).toEqual([180, 56]);
  await expect(page.getByLabel("Text height in points")).toHaveValue("56");
  // Its corner is pulled to change the box.
  const pull = async (by: { x: number; y: number }) => {
    const corner = await page.locator(".layout-handle.se").boundingBox();
    if (!corner) throw new Error("The picked text has no corners.");
    await drag(page, { x: corner.x + corner.width / 2, y: corner.y + corner.height / 2 }, by);
  };
  await textBox.click();
  await pull({ x: 40, y: 30 });
  await expect.poll(async () => (await textNow())?.width).toBe(220);
  expect(await textNow()).toMatchObject({ x: made.x, y: made.y, height: 86 });
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", /Resize text on layout/);
  await expect.poll(async () => Math.round((await textBox.boundingBox())?.width ?? 0)).toBe(220);
  // Pulled in further than its words need, the box stops at what they need: the words never wrap.
  await pull({ x: -200, y: -80 });
  await expect.poll(async () => (await textNow())?.height).toBe(56);
  const least = (await textNow())?.width ?? 0;
  expect(least).toBeGreaterThan(130);
  expect(least).toBeLessThan(175);
  await expect.poll(async () => Math.round((await textBox.boundingBox())?.width ?? 0)).toBe(least);

  // Dragged by its middle it moves, and keeps its box.
  await drag(page, { x: box.x + 40, y: box.y + 30 }, { x: 20, y: 10 });
  await expect.poll(async () => (await textNow())?.x).toBe(made.x + 20);
  expect(await textNow()).toMatchObject({ y: made.y + 10, width: least, height: 56 });

  await page.getByLabel("Text colour").fill("#d43b3b");
  await page.getByLabel("Text colour").blur();
  await expect.poll(async () => (await textNow())?.color).toBe("#d43b3b");
  await page.getByLabel("Text width in points").fill("200");
  await page.getByLabel("Text width in points").press("Enter");
  await expect.poll(async () => (await textNow())?.width).toBe(200);
  // The line around the box is recoloured, and taken away.
  await page.getByLabel("Colour of the line around the text").fill("#336699");
  await page.getByLabel("Colour of the line around the text").blur();
  await expect.poll(async () => (await textNow())?.border).toBe("#336699");
  await page.getByLabel("Line around the box").click();
  await expect.poll(async () => (await textNow())?.border ?? null).toBe(null);
  await expect(page.getByLabel("Colour of the line around the text")).toHaveCount(0);

  await layoutRows(page).first().getByRole("button", { name: "Rename Layout 1" }).click();
  await page.getByLabel("Layout name").fill("Figure 1");
  await page.getByLabel("Layout name").press("Enter");
  await expect(layoutRows(page).first()).toContainText("Figure 1");

  // The test host asks for the path in a prompt, where the app shows a save box.
  page.once("dialog", (dialog) => void dialog.accept(exported));
  await page.getByLabel("Export resolution").selectOption("150");
  await page.getByRole("button", { name: "Export PNG" }).click();
  await expect(page.locator(".toast", { hasText: "Exported Figure 1: 1,275 by 1,650 pixels at 150 dpi." })).toBeVisible();
  expect(existsSync(exported)).toBe(true);
  const png = readFileSync(exported);
  expect(png.subarray(1, 4).toString("latin1")).toBe("PNG");
  // A letter page at 150 dots per inch.
  expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([1275, 1650]);

  // As PDF: shapes, so the resolution is not asked for.
  await page.getByLabel("Export format").selectOption("pdf");
  await expect(page.getByLabel("Export resolution")).toBeDisabled();
  page.once("dialog", (dialog) => void dialog.accept(join(folder, "Figure 1.pdf")));
  await page.getByRole("button", { name: "Export PDF" }).click();
  await expect(page.locator(".toast", { hasText: "Exported Figure 1 as PDF: 612 by 792 points." })).toBeVisible();
  expect(readFileSync(join(folder, "Figure 1.pdf")).subarray(0, 5).toString("latin1")).toBe("%PDF-");
  await page.getByLabel("Export format").selectOption("png");
});

test("a layout is repeated over a group, page by page, and exported as a batch", async ({ page }) => {
  const samples = await engine<{ id: number }[]>(page, "samples.list");
  await engine(page, "groups.create", { name: "Pair", live: false, samples: samples.map((row) => row.id) });
  await page.goto("/");
  await page.getByRole("button", { name: "Layouts", exact: true }).click();
  await expect(plotBox(page)).toBeVisible();

  const step = page.locator(".layouts-step-name");
  await page.getByLabel("Group to repeat over").selectOption({ label: "Pair (2)" });
  await expect(step).toHaveText("1 of 2: Layout A.fcs");
  await expect(page.getByRole("button", { name: "Previous sample" })).toBeDisabled();
  await page.getByRole("button", { name: "Next sample" }).click();
  await expect(step).toHaveText("2 of 2: Layout B.fcs");
  await expect(page.getByRole("button", { name: "Next sample" })).toBeDisabled();
  await expect.poll(() => pictureWidth(page)).toBe(1224);

  // A page for each sample, named after it.
  page.once("dialog", (dialog) => void dialog.accept(join(folder, "Batch.png")));
  await page.getByLabel("Export resolution").selectOption("72");
  await page.getByRole("button", { name: "Export batch" }).click();
  await expect(page.locator(".toast", { hasText: "Exported Figure 1 for 2 samples of Pair: 2 images at 72 dpi." })).toBeVisible();
  for (const name of ["Batch-1-Layout_A.png", "Batch-2-Layout_B.png"]) {
    const png = readFileSync(join(folder, name));
    expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([612, 792]);
  }

  // A grid: one image, two tiles across.
  await page.getByLabel("Batch arrangement").selectOption("grid");
  await page.getByLabel("Tiles in a row").fill("2");
  page.once("dialog", (dialog) => void dialog.accept(join(folder, "Grid.png")));
  await page.getByRole("button", { name: "Export batch" }).click();
  await expect(page.locator(".toast", { hasText: "Exported Figure 1 for 2 samples of Pair: 1 image at 72 dpi." })).toBeVisible();
  expect(existsSync(join(folder, "Grid.png"))).toBe(true);

  // To PDF: one file, a page per sample.
  await page.getByLabel("Batch arrangement").selectOption("pages");
  await page.getByLabel("Export format").selectOption("pdf");
  page.once("dialog", (dialog) => void dialog.accept(join(folder, "Batch.pdf")));
  await page.getByRole("button", { name: "Export batch" }).click();
  await expect(page.locator(".toast", { hasText: "Exported Figure 1 for 2 samples of Pair: a PDF of 2 pages." })).toBeVisible();
  expect(readFileSync(join(folder, "Batch.pdf")).toString("latin1")).toContain("/Count 2");
  await page.getByLabel("Export format").selectOption("png");

  // Back to the layout as it is stored.
  await page.getByLabel("Group to repeat over").selectOption({ label: "No group" });
  await expect(step).toHaveCount(0);
});

test("a layout is removed, and undo brings it back", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Layouts", exact: true }).click();
  await expect(layoutRows(page)).toHaveCount(1);
  await layoutRows(page).first().getByRole("button", { name: "Remove Figure 1" }).click();
  await expect(layoutRows(page)).toHaveCount(0);
  await expect(page.getByText("No layouts yet")).toBeVisible();
  expect(await stored(page)).toEqual([]);

  await page.getByRole("button", { name: /^Undo/ }).click();
  await expect(layoutRows(page)).toHaveCount(1);
  await expect(plotBox(page)).toBeVisible();

  // Back to the samples, the way in.
  await page.getByRole("button", { name: "Samples", exact: true }).click();
  await expect(page.getByRole("listbox", { name: "Sample list" })).toBeVisible();

  await engine(page, "workspace.close");
});
