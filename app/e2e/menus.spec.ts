import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

// The workspace menu's sections, the groups of the population menu and the
// samples' right-click menu, against the real engine.

const here = dirname(fileURLToPath(import.meta.url));
/** The public FCS files of the reader's tests. */
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const workspace = join(scratch, "Menus test.flowgo");
const FORTESSA = "fortessa_fcs3.0_float_be.fcs";

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

const rows = (page: Page) => page.getByRole("listbox", { name: "Sample list" }).getByRole("option");
const row = (page: Page, name: string) => rows(page).filter({ hasText: name });
const menu = (page: Page, name: string) => page.getByRole("menu", { name });
const labels = (page: Page, name: string) => menu(page, name).locator(".menu-label");

test.describe.configure({ mode: "serial" });

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("the workspace menu lists its entries in sections", async ({ page }) => {
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [fixtures] });
  const samples = await engine<{ id: number; name: string }[]>(page, "samples.list");
  await engine(page, "gates.add", {
    sample: samples.find((sample) => sample.name === FORTESSA)?.id,
    name: "Cells",
    gate: { type: "polygon", x: 0, y: 1, vertices: [[0, 0], [100000, 0], [100000, 100000], [0, 100000]] },
  });
  await page.goto("/");
  await page.getByRole("button", { name: "Menus test" }).click();
  await expect(page.locator(".menu-heading")).toHaveText(["Workspace", "FlowJo", "Sample data", "Templates", "Gating-ML", "FlowGo"]);
  await expect(page.getByRole("menuitem")).toHaveCount(15);
  // Every entry stays on one line.
  const heights = await page.getByRole("menuitem").locator(".menu-label").evaluateAll((all) => all.map((one) => one.clientHeight));
  expect(new Set(heights).size).toBe(1);
  await expect(page.getByRole("group", { name: "Gating-ML" }).getByRole("menuitem")).toHaveText(["Import gates…", "Export gates…"]);
});

test("the population menu opens its groups in place, with the mouse and the keys", async ({ page }) => {
  await page.goto("/");
  await row(page, FORTESSA).click();
  await page.getByRole("treeitem").filter({ hasText: "Cells" }).click({ button: "right" });
  const top = ["Show in the plot", "Rename", "See the math", "Apply gates to", "Export", "Analyze", "Delete"];
  await expect(labels(page, "Population")).toHaveText(top);

  await page.getByRole("menuitem", { name: "Export" }).click();
  await expect(menu(page, "Population").getByRole("group", { name: "Export" })).toContainText("Every sample joined into one FCS…");
  // Opening another group closes the first.
  await page.getByRole("menuitem", { name: "Analyze" }).click();
  await expect(menu(page, "Population").getByRole("group", { name: "Export" })).toHaveCount(0);
  await expect(menu(page, "Population").getByRole("group", { name: "Analyze" }).getByRole("menuitem")).toHaveCount(8);

  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("menuitem", { name: "Cell images…" })).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(labels(page, "Population")).toHaveText(top);
  await expect(page.getByRole("menuitem", { name: "Analyze" })).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("menuitem", { name: "Plugins…" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(menu(page, "Population")).toHaveCount(0);
});

test("a right-click on a sample applies its gates, opens its keywords and shows its file", async ({ page }) => {
  await page.goto("/");
  await row(page, FORTESSA).click({ button: "right" });
  // The sample clicked is the one picked.
  await expect(row(page, FORTESSA)).toHaveAttribute("aria-selected", "true");
  await expect(labels(page, "Sample")).toHaveText([
    "Apply its gates to",
    "Add to group",
    "Keywords…",
    "Plate map…",
    "Show in folder",
    "Remove from workspace",
  ]);
  await page.getByRole("menuitem", { name: "Apply its gates to" }).click();
  await page.getByRole("menuitem", { name: "All other samples" }).click();
  await expect(page.locator(".toast", { hasText: "Applied these gates to" })).toBeVisible();

  await row(page, FORTESSA).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Show in folder" }).click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { flowgoShownFile?: string }).flowgoShownFile ?? ""))
    .toContain(FORTESSA);

  await row(page, FORTESSA).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Keywords…" }).click();
  await expect(page.getByRole("dialog", { name: "Keywords" })).toBeVisible();
});

test("with several samples selected, group and remove act on all of them", async ({ page }) => {
  await page.goto("/");
  await expect(rows(page).nth(2)).toBeVisible();
  const all = await rows(page).count();
  await rows(page).nth(0).click();
  await rows(page).nth(1).click({ modifiers: ["ControlOrMeta"] });
  await rows(page).nth(0).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Add 2 samples to group" }).click();
  await page.getByRole("menuitem", { name: "New group…" }).click();
  await page.getByLabel("Group name").fill("Controls");
  await expect(page.getByLabel("Put the selected samples in it")).toBeChecked();
  await page.getByRole("button", { name: "Create group" }).click();
  const controls = page.getByRole("listbox", { name: "Groups" }).getByRole("option", { name: "Controls" });
  await expect(controls.locator(".group-count")).toHaveText("2");
  await page.getByRole("listbox", { name: "Groups" }).getByRole("option", { name: "All Samples" }).click();

  // A sample outside the selection is picked alone.
  await rows(page).nth(2).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Add to group" }).click();
  await page.getByRole("menuitem", { name: "Controls" }).click();
  await expect(controls.locator(".group-count")).toHaveText("3");

  await rows(page).nth(0).click();
  await rows(page).nth(1).click({ modifiers: ["ControlOrMeta"] });
  await rows(page).nth(1).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Remove 2 samples from workspace" }).click();
  await expect(rows(page)).toHaveCount(all - 2);
  await engine(page, "workspace.close");
});
