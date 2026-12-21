import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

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
