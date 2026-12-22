import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// The table editor, against the real engine: a table is made, columns are
// added, the preview shows FlowJo's numbers with Mean and SD, and undo
// takes a column back.

const here = dirname(fileURLToPath(import.meta.url));
/** The public FCS files of the reader's tests. */
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const workspace = join(scratch, "Tables test.flowgo");
const FORTESSA = "fortessa_fcs3.0_float_be.fcs";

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

test("a table is made, previewed and undone", async ({ page }) => {
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [join(fixtures, FORTESSA)] });
  await page.goto("/");
  await expect(page.getByText(FORTESSA).first()).toBeVisible();

  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "Tables…" }).click();
  const dialog = page.getByRole("dialog", { name: "Tables" });
  // Nothing is gated, so there is no percent of a parent to start from.
  await expect(dialog.getByRole("heading", { name: "No tables yet" })).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Percent of parent" })).toBeDisabled();
  await dialog.getByRole("button", { name: "New table" }).click();
  await expect(dialog.getByRole("option", { name: "Table 1" })).toBeVisible();

  // A count of all events, then a keyword.
  await dialog.getByRole("button", { name: "Add column" }).click();
  const columns = dialog.getByRole("table", { name: "Columns" });
  await expect(columns.getByRole("row")).toHaveCount(2);
  await dialog.getByLabel("Column kind").selectOption("keyword");
  await dialog.getByLabel("Keyword name").fill("$FIL");
  await dialog.getByRole("button", { name: "Add column" }).click();
  await expect(columns.getByRole("row")).toHaveCount(3);

  // A formula over the count, its reference inserted from the list.
  await dialog.getByLabel("Column kind").selectOption("formula");
  await dialog.getByLabel("Formula header").fill("Twice");
  await dialog.getByLabel("Insert reference").selectOption("Count");
  await dialog.getByLabel("Formula", { exact: true }).pressSequentially("*2");
  await expect(dialog.getByLabel("Formula", { exact: true })).toHaveValue('<Cell column="Count"/>*2');
  await dialog.getByRole("button", { name: "Add column" }).click();
  await expect(columns.getByRole("row")).toHaveCount(4);

  const preview = dialog.getByRole("table", { name: "Preview" });
  await expect(preview.getByRole("columnheader", { name: "Count" })).toBeVisible();
  await expect(preview.getByRole("row", { name: /fortessa/ })).toBeVisible();
  await expect(preview.getByRole("row", { name: /^Mean/ })).toBeVisible();
  await expect(preview.getByRole("columnheader", { name: "Twice" })).toBeVisible();
  const row = preview.getByRole("row", { name: /fortessa/ });
  const count = Number((await row.getByRole("cell").nth(0).innerText()).trim());
  await expect(row.getByRole("cell").nth(2)).toHaveText(String(count * 2));

  // Undo takes the formula column back.
  await page.keyboard.press("Escape");
  await page.keyboard.press("Control+z");
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "Tables…" }).click();
  await expect(dialog.getByRole("table", { name: "Columns" }).getByRole("row")).toHaveCount(3);
});

test("a starter table has a column for each population or stained marker", async ({ page }) => {
  await engine(page, "workspace.create", { path: join(scratch, "Starter tables.flowgo") });
  const stained = join(scratch, "starters-made.fcs");
  writeSyntheticFcs(stained, 2000);
  await engine(page, "samples.add", { paths: [stained] });
  const sample = (await engine<{ id: number }[]>(page, "samples.list"))[0]?.id as number;
  const gate = (name: string, parent?: number) =>
    engine<{ ids: number[] }>(page, "gates.add", {
      sample,
      name,
      parent,
      gate: { type: "polygon", x: 0, y: 1, vertices: [[0, 0], [200000, 0], [200000, 200000], [0, 200000]] },
    });
  const cells = (await gate("Cells")).ids[0] as number;
  await gate("Live", cells);
  await page.goto("/");
  await page.getByRole("option", { name: /starters-made/ }).click();
  await page.getByRole("treeitem", { name: /Live/ }).click();

  const openTables = async () => {
    await page.getByRole("button", { name: "Analyze", exact: true }).click();
    await page.getByRole("menuitem", { name: "Tables…" }).click();
  };
  const dialog = page.getByRole("dialog", { name: "Tables" });
  const columns = dialog.getByRole("table", { name: "Columns" });
  await openTables();
  await dialog.getByRole("button", { name: "Percent of parent" }).click();
  await expect(dialog.getByRole("option", { name: "Percent of parent" })).toBeVisible();
  await expect(columns.getByRole("row")).toHaveCount(3);
  await expect(dialog.getByRole("table", { name: "Preview" }).getByRole("columnheader", { name: /Live.*Freq\. of Parent/ })).toBeVisible();

  // One step of undo takes the whole table back, and the starters return.
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await page.getByRole("button", { name: "Undo" }).click();
  await openTables();
  await dialog.getByRole("button", { name: "Event counts" }).click();
  await expect(columns.getByRole("row")).toHaveCount(3);
  await dialog.getByRole("button", { name: "Remove", exact: true }).click();

  // The medians are of the population picked in the gating tree.
  const medians = dialog.getByRole("button", { name: "Median of each stained marker" });
  await expect(medians).toHaveAttribute("title", /in Cells \/ Live/);
  await medians.click();
  await expect(columns.getByRole("row")).toHaveCount(4);
  await expect(dialog.getByRole("option", { name: "Median of each stained marker" })).toBeVisible();
  await expect(dialog.getByRole("table", { name: "Preview" }).getByRole("columnheader", { name: /Live.*Median/ }).first()).toBeVisible();
});
