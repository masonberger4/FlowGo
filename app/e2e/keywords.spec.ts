import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

// Keyword editing, against the real engine: the file's keywords are listed,
// layout keywords are locked, a keyword set in the workspace shows with the
// file's value beside it, and revert takes it back.

const here = dirname(fileURLToPath(import.meta.url));
/** The public FCS files of the reader's tests. */
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const workspace = join(scratch, "Keywords test.flowgo");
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

test("a keyword is set in the workspace and reverted", async ({ page }) => {
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [join(fixtures, FORTESSA)] });
  await page.goto("/");
  await page.getByText(FORTESSA).first().click();

  await page.getByRole("button", { name: "Keywords test" }).click();
  await page.getByRole("menuitem", { name: "Keywords…" }).click();
  const dialog = page.getByRole("dialog", { name: "Keywords" });
  await expect(dialog.getByRole("row", { name: /\$PAR/ })).toBeVisible();

  // The filter narrows the list.
  await dialog.getByLabel("Filter keywords").fill("$fil");
  await expect(dialog.getByRole("row")).toHaveCount(2);
  await dialog.getByLabel("Filter keywords").fill("");

  await dialog.getByLabel("Keyword", { exact: true }).fill("Treatment");
  await dialog.getByLabel("Value", { exact: true }).fill("Drug A");
  await dialog.getByRole("button", { name: "Set" }).click();
  const row = dialog.getByRole("row", { name: /Treatment/ });
  await expect(row).toContainText("Drug A (added)");

  // A file keyword shows the file's value beside the edit.
  await dialog.getByRole("row", { name: /\$FIL/ }).click();
  await expect(dialog.getByLabel("Value", { exact: true })).not.toHaveValue("");
  await dialog.getByLabel("Value", { exact: true }).fill("renamed.fcs");
  await dialog.getByRole("button", { name: "Set" }).click();
  await expect(dialog.getByRole("row", { name: /\$FIL/ })).toContainText("renamed.fcs (file:");

  await dialog.getByRole("button", { name: "Revert Treatment" }).click();
  await expect(row).toHaveCount(0);
});
