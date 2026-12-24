import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// Tables with one row per condition, against the real engine: the rows are
// put together from a plate map, set against a control, opened to their
// math and taken back.

const folder = join(process.env.FLOWGO_E2E_DIR ?? "", "conditions");

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("a table has one row per condition, against its control", async ({ page }) => {
  mkdirSync(folder, { recursive: true });
  const files = ["A01", "A02", "A03", "A04"].map((well) => join(folder, `${well}-well.fcs`));
  files.forEach((path, index) => writeSyntheticFcs(path, 1000 * (index + 1), 71 + index));
  await engine(page, "workspace.create", { path: join(folder, "Conditions test.flowgo") });
  await engine(page, "samples.add", { paths: files });
  await engine(page, "tables.create", { name: "Results", columns: [{ kind: "statistic", path: [], stat: "count" }] });
  await page.goto("/");
  await expect(page.getByText("A01-well.fcs").first()).toBeVisible();

  const open = async () => {
    await page.getByRole("button", { name: "Analyze", exact: true }).click();
    await page.getByRole("menuitem", { name: "Tables…" }).click();
  };
  const dialog = page.getByRole("dialog", { name: "Tables" });
  // Without a plate map there are no conditions, and the way to one is there.
  await open();
  await expect(dialog.getByLabel("One row per")).toBeDisabled();
  await dialog.getByRole("button", { name: "Plate map…" }).click();
  const map = page.getByRole("dialog", { name: "Plate map" });
  await map.getByLabel("Plate map text").fill("Well\tCells\tStain\nA1-A2\tHeLa\tIgG\nA3-A4\tHeLa\tHER2\n");
  await map.getByRole("button", { name: "Apply" }).click();
  await expect(map).toHaveCount(0);

  await open();
  await dialog.getByLabel("One row per").selectOption("condition");
  const preview = dialog.getByRole("table", { name: "Preview" });
  await expect(preview.getByRole("row")).toHaveCount(3);
  await expect(preview.getByRole("row", { name: "HeLa IgG 1500 707 2" })).toBeVisible();

  await dialog.getByLabel("Compare by").selectOption("Stain");
  await dialog.getByLabel("Control", { exact: true }).selectOption("IgG");
  await expect(preview.getByRole("columnheader", { name: "Count | Ratio to control" })).toBeVisible();
  await expect(preview.getByRole("row", { name: "HeLa HER2 IgG 3500 707 2 2.33" })).toBeVisible();
  await dialog.getByLabel("Shown as").selectOption("difference");
  await expect(preview.getByRole("row", { name: "HeLa HER2 IgG 3500 707 2 2000" })).toBeVisible();

  // The difference opens to its two means, and a mean to its wells.
  await preview.getByRole("button", { name: "2000" }).click();
  const math = page.getByRole("dialog", { name: "The math" });
  await expect(math.getByText("3500 − 1500")).toBeVisible();
  await math.getByRole("button", { name: "1500" }).first().click();
  await expect(math.getByText("A02-well.fcs")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(math).toHaveCount(0);

  // A stain can have no control, and undo gives it back.
  await dialog.getByText("Another control for some").click();
  await dialog.getByLabel("Control of HER2").selectOption("none");
  await expect(preview.getByRole("row", { name: "HeLa HER2 3500 707 2" })).toBeVisible();
  await engine(page, "history.undo");
  await dialog.getByLabel("One row per").selectOption("sample");
  await expect(preview.getByRole("row")).toHaveCount(7);
});
