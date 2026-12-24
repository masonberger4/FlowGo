import { existsSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

// "Save a copy…" and "Versions…" in the workspace menu, against the real
// engine.

const here = dirname(fileURLToPath(import.meta.url));
/** The public FCS files of the reader's tests. */
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const FORTESSA = "fortessa_fcs3.0_float_be.fcs";

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

const population = (page: Page, name: string) => page.getByRole("treeitem").filter({ hasText: name });

async function pick(page: Page, workspace: string, entry: string) {
  await page.getByRole("button", { name: workspace, exact: true }).click();
  await page.getByRole("menuitem", { name: entry }).click();
}

async function gate(page: Page, sample: number, name: string) {
  await engine(page, "gates.add", {
    sample,
    name,
    gate: { type: "polygon", x: 0, y: 1, vertices: [[0, 0], [100000, 0], [100000, 100000], [0, 100000]] },
  });
}

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("a version is saved, gone back to, and the work until then is kept", async ({ page }) => {
  await engine(page, "workspace.create", { path: join(scratch, "Versions test.flowgo") });
  const { added } = await engine<{ added: number[] }>(page, "samples.add", { paths: [join(fixtures, FORTESSA)] });
  const sample = added[0] ?? 0;
  await gate(page, sample, "Cells");
  await page.goto("/");
  await page.getByRole("option", { name: FORTESSA }).click();
  await expect(population(page, "Cells")).toBeVisible();

  const dialog = page.getByRole("dialog", { name: "Versions" });
  await pick(page, "Versions test", "Versions…");
  await expect(dialog).toContainText("No versions yet.");
  await expect(dialog.getByRole("button", { name: "Save version" })).toBeDisabled();
  await dialog.getByLabel("Version name").fill("First pass");
  await page.keyboard.press("Enter");
  await expect(dialog.getByRole("row").filter({ hasText: "First pass" })).toContainText("Open now");
  await expect(dialog.getByLabel("Version name")).toHaveValue("");
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  await gate(page, sample, "Second");
  await page.reload();
  await page.getByRole("option", { name: FORTESSA }).click();
  await expect(population(page, "Second")).toBeVisible();

  await pick(page, "Versions test", "Versions…");
  await dialog.getByRole("button", { name: "Go back to First pass" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(population(page, "Second")).toHaveCount(0);
  await expect(population(page, "Cells")).toBeVisible();
  await expect(page.getByText("Went back to “First pass”.")).toBeVisible();

  // The work until then: by undo, and as a version.
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(population(page, "Second")).toBeVisible();
  await page.getByRole("button", { name: "Redo" }).click();
  await expect(population(page, "Second")).toHaveCount(0);
  await pick(page, "Versions test", "Versions…");
  await dialog.getByRole("button", { name: "Go back to Before going back to First pass" }).click();
  await expect(population(page, "Second")).toBeVisible();

  // Deleting asks first.
  await pick(page, "Versions test", "Versions…");
  await expect(dialog.getByRole("row")).toHaveCount(3);
  await dialog.getByRole("button", { name: "Delete First pass" }).click();
  await dialog.getByRole("button", { name: "Keep" }).click();
  await expect(dialog.getByRole("row")).toHaveCount(3);
  await dialog.getByRole("button", { name: "Delete First pass" }).click();
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(dialog.getByRole("row")).toHaveCount(2);
  await expect(population(page, "Second")).toBeVisible();
});

test("a copy is saved beside the workspace, which stays open", async ({ page }) => {
  await engine(page, "workspace.create", { path: join(scratch, "Copy test.flowgo") });
  await engine(page, "samples.add", { paths: [join(fixtures, FORTESSA)] });
  const copy = join(scratch, "Copied");
  page.on("dialog", (dialog) => void dialog.accept(copy));
  await page.goto("/");
  await pick(page, "Copy test", "Save a copy…");
  await expect(page.getByText("Saved a copy. You are still working in Copy test.")).toBeVisible();
  expect(existsSync(`${copy}.flowgo`)).toBe(true);
  await expect(page.getByRole("button", { name: "Copy test", exact: true })).toBeVisible();

  // The same name again is refused.
  await pick(page, "Copy test", "Save a copy…");
  await expect(page.getByText("already exists")).toBeVisible();

  const state = await engine<{ samples: number }>(page, "workspace.open", { path: `${copy}.flowgo` });
  expect(state.samples).toBe(1);
});
