import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// Plate maps, against the real engine: a pasted list is previewed, applied
// in one step, shown with the samples and undone; a file is read; what is
// unclear cannot be applied.

const folder = join(process.env.FLOWGO_E2E_DIR ?? "", "plate map");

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

test("a plate map is pasted, checked, applied and undone", async ({ page }) => {
  mkdirSync(folder, { recursive: true });
  const files = ["A01-one.fcs", "A02-two.fcs", "B01-three.fcs", "B02-four.fcs"];
  files.forEach((name, index) => writeSyntheticFcs(join(folder, name), 2000 + index, 61 + index));
  await engine(page, "workspace.create", { path: join(folder, "Plate map test.flowgo") });
  await engine(page, "samples.add", { paths: files.map((name) => join(folder, name)) });
  await page.goto("/");

  const open = async () => {
    await page.getByRole("button", { name: "Plate map test" }).click();
    await page.getByRole("menuitem", { name: "Plate map…" }).click();
  };
  await open();
  const dialog = page.getByRole("dialog", { name: "Plate map" });
  const apply = dialog.getByRole("button", { name: "Apply" });
  await expect(apply).toBeDisabled();

  // Two lines that disagree stop it.
  const text = dialog.getByLabel("Plate map text");
  await text.fill("Well\tStain\nA1\tPE\nA1\tAPC");
  await expect(dialog.getByText("Stain of A01-one.fcs is both PE and APC.")).toBeVisible();
  await expect(apply).toBeDisabled();

  await text.fill("Well\tCell line\tStain\tNotes\nA1-A2\tHeLa\tPE\tx\nB1\tK562\tAPC\ty\n");
  await expect(dialog.getByText("3 of 4 samples in the map")).toBeVisible();
  await expect(dialog.getByRole("row", { name: "A2 A02-two.fcs HeLa PE x" })).toBeVisible();
  // A column can be left out, and another gets its own name.
  await dialog.getByLabel("Use Notes").uncheck();
  await dialog.getByLabel("Name of Stain").fill("Antibody");
  await expect(dialog.getByRole("columnheader", { name: "Antibody" })).toBeVisible();
  await expect(dialog.getByRole("columnheader", { name: "Notes" })).toHaveCount(0);
  await apply.click();
  await expect(dialog).toHaveCount(0);

  // The sample list shows what each sample holds and filters by it.
  const rows = page.getByRole("listbox", { name: "Sample list" }).getByRole("option");
  await expect(rows.first()).toContainText("PE · HeLa");
  await page.getByRole("searchbox").fill("k562");
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("B01-three.fcs");
  await page.getByRole("searchbox").fill("");

  await page.getByRole("button", { name: "Undo" }).click();
  await expect(rows.first()).not.toContainText("HeLa");

  // A layout from a file, and a list to fill in.
  writeFileSync(join(folder, "map.csv"), "Dose,1,2\nA,10,20\nB,30,\n");
  await open();
  page.once("dialog", (box) => void box.accept(join(folder, "map.csv")));
  await dialog.getByRole("button", { name: "Choose a file…" }).click();
  await expect(dialog.getByRole("row", { name: "B1 B01-three.fcs 30" })).toBeVisible();
  page.once("dialog", (box) => void box.accept(join(folder, "List.xlsx")));
  await dialog.getByRole("button", { name: "Save a list to fill in…" }).click();
  await expect.poll(() => existsSync(join(folder, "List.xlsx"))).toBe(true);
  await apply.click();
  await expect(rows.first()).toContainText("10");

  await engine(page, "workspace.close");
});
