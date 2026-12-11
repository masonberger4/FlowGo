import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

// Derived parameters, against the real engine: a formula is read as it is
// typed, a parameter made from it joins the sample's parameters, and undo
// takes it away again.

const here = dirname(fileURLToPath(import.meta.url));
/** The public FCS files of the reader's tests. */
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const workspace = join(scratch, "Derived test.flowgo");
const FORTESSA = "fortessa_fcs3.0_float_be.fcs";

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

interface ScaleRow {
  index: number;
  name: string;
}

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("a derived parameter is made from a formula and undone", async ({ page }) => {
  await engine(page, "workspace.create", { path: workspace });
  const added = await engine<{ added: number[] }>(page, "samples.add", { paths: [join(fixtures, FORTESSA)] });
  const sample = added.added[0];
  const own = await engine<ScaleRow[]>(page, "scales.list", { sample });
  const [a, b] = [own[0]?.name ?? "", own[1]?.name ?? ""];
  await page.goto("/");

  await page.getByRole("button", { name: "Derived test" }).click();
  await page.getByRole("menuitem", { name: "Derived parameters…" }).click();
  const dialog = page.getByRole("dialog", { name: "Derived parameters" });
  await expect(dialog).toContainText("No derived parameters yet.");

  // A formula that cannot be read says why, before anything is saved.
  await dialog.getByLabel("Name").fill("Ratio");
  await dialog.getByLabel("Formula").fill(`${a} / ${b}`);
  await expect(dialog.getByRole("alert")).toContainText("square brackets");

  await dialog.getByLabel("Formula").fill(`[${a}] / [${b}]`);
  await expect(dialog).toContainText(`Reads as ([${a}] / [${b}])`);
  await dialog.getByLabel("Axis to").fill("10");
  await dialog.getByRole("button", { name: "Create" }).click();
  const row = dialog.getByRole("row", { name: /Ratio/ });
  await expect(row).toContainText(`[${a}] / [${b}]`);
  await expect(row.getByRole("cell").nth(2)).toHaveText("1");

  const after = await engine<ScaleRow[]>(page, "scales.list", { sample });
  expect(after.map((r) => r.name)).toEqual([...own.map((r) => r.name), "Ratio"]);

  // Undo takes it away, and the open dialog follows.
  await dialog.getByRole("button", { name: "Close" }).click();
  await page.getByRole("button", { name: "Undo" }).click();
  await page.getByRole("button", { name: "Derived test" }).click();
  await page.getByRole("menuitem", { name: "Derived parameters…" }).click();
  await expect(dialog).toContainText("No derived parameters yet.");
  const undone = await engine<ScaleRow[]>(page, "scales.list", { sample });
  expect(undone).toHaveLength(own.length);
});
