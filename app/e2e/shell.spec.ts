import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

const here = dirname(fileURLToPath(import.meta.url));
/** The public FCS files of the reader's tests. */
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const workspace = join(scratch, "Browser test.flowgo");

/** In the browser there are no system dialogs: a path is typed into a prompt. */
function answerPrompt(page: Page, text: string): void {
  page.once("dialog", (dialog) => void dialog.accept(text));
}

const rows = (page: Page) => page.locator(".sample-row");
const painted = (page: Page) => page.locator("canvas[data-painted]");

/**
 * How many samples the list shows, read once the list has drawn. `count()` on its own does not wait, so
 * straight after a page load it can run before the engine has answered and see an empty list.
 */
async function shownRows(page: Page): Promise<number> {
  await expect(rows(page).first()).toBeVisible();
  const label = (await page.locator(".count").innerText()).split(" of ")[0] ?? "";
  const listed = Number(label.replaceAll(",", ""));
  await expect(rows(page)).toHaveCount(listed);
  return listed;
}

/** How many pixels of the plot carry a colour of the density ramp. */
async function rampPixels(page: Page): Promise<number> {
  return page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>("canvas[data-painted]");
    const context = canvas?.getContext("2d");
    if (!canvas || !context) return -1;
    const { data } = context.getImageData(0, 0, canvas.width, canvas.height);
    let count = 0;
    // The ramp is teal: clearly more green than red. Axes and text are grey.
    for (let i = 0; i < data.length; i += 4) {
      if ((data[i + 1] ?? 0) - (data[i] ?? 0) > 40) count++;
    }
    return count;
  });
}

test.describe.configure({ mode: "serial" });

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
  await page.goto("/");
});

test("starts on a screen that offers a workspace", async ({ page }) => {
  await expect(page.getByRole("heading", { name: "FlowGo" })).toBeVisible();
  await expect(page.getByRole("button", { name: "New workspace" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Undo" })).toBeDisabled();
  await expect(page.locator(".statusbar")).toContainText("No workspace open");
  await expect(page.locator(".statusbar")).toContainText("of 2 GB");
});

test("creates a workspace and adds a folder of FCS files", async ({ page }) => {
  answerPrompt(page, workspace);
  await page.getByRole("button", { name: "New workspace" }).click();
  await expect(page.getByText("No samples yet")).toBeVisible();
  await expect(page).toHaveTitle("Browser test - FlowGo");
  await expect(page.locator(".statusbar")).toContainText("Every change is saved");

  answerPrompt(page, fixtures);
  await page.getByRole("button", { name: "Add a folder" }).click();
  const count = await shownRows(page);
  expect(count).toBeGreaterThanOrEqual(5);
  await expect(page.locator(".toast")).toContainText(`Added ${count} samples`);
  await expect(page.locator(".statusbar")).toContainText(`${count} samples`);
  await expect(page.getByRole("option", { name: /fortessa_fcs3\.0_float_be\.fcs/ })).toBeVisible();

  // The same folder again adds nothing and says why.
  answerPrompt(page, fixtures);
  await page.getByRole("button", { name: "Add samples" }).click();
  await page.getByRole("menuitem", { name: "A folder of FCS files…" }).click();
  await expect(page.locator(".toast.error")).toContainText("left out");
  await page.locator(".toast.error").getByRole("button", { name: "Details" }).click();
  await expect(page.locator(".toast-detail")).toContainText("already in the workspace");
  await expect(rows(page)).toHaveCount(count);
});

test("undo takes the samples away and redo brings them back", async ({ page }) => {
  const count = await shownRows(page);
  expect(count).toBeGreaterThanOrEqual(5);
  const undo = page.getByRole("button", { name: "Undo" });
  const redo = page.getByRole("button", { name: "Redo" });
  await expect(undo).toHaveAttribute("title", `Undo: Add ${count} samples (Ctrl+Z)`);
  await expect(redo).toBeDisabled();

  await undo.click();
  await expect(page.getByText("No samples yet")).toBeVisible();
  await expect(undo).toBeDisabled();
  await expect(redo).toHaveAttribute("title", `Redo: Add ${count} samples (Ctrl+Y)`);

  // By keyboard as well.
  await page.keyboard.press("Control+y");
  await expect(rows(page)).toHaveCount(count);
  await page.keyboard.press("Control+z");
  await expect(rows(page)).toHaveCount(0);
  await page.keyboard.press("Control+Shift+z");
  await expect(rows(page)).toHaveCount(count);
});

test("plots the selected sample without a graphics card", async ({ page }) => {
  await page.getByRole("option", { name: /fortessa_fcs3\.0_float_be\.fcs/ }).click();
  await expect(painted(page)).toHaveAttribute("data-painted", /\|/);
  expect(await rampPixels(page)).toBeGreaterThan(100);
  await expect(page.locator(".plot-foot")).toContainText(/events · .+ (linear|biexponential|log)/);

  // Another parameter on the y axis draws another plot.
  const before = await painted(page).getAttribute("data-painted");
  const y = page.getByLabel("Y axis parameter");
  const current = await y.inputValue();
  const other = (await y.locator("option").count()) - (current === "0" ? 1 : 2);
  await y.selectOption({ index: other === Number(current) ? 0 : other });
  await expect(painted(page)).not.toHaveAttribute("data-painted", before ?? "");
  expect(await rampPixels(page)).toBeGreaterThan(100);

  // Under the pointer: the values and the number of events there.
  const box = await page.locator(".plot-overlay").boundingBox();
  if (box === null) throw new Error("The plot has no size.");
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await expect(page.getByTestId("probe")).toContainText(/events? in this bin/);

  // The engine read events for this, inside its budget.
  await expect(page.locator(".memory")).not.toContainText("0 B of");
});

test("filters and sorts the list", async ({ page }) => {
  const count = await shownRows(page);
  await page.getByPlaceholder("Filter by name, well or plate").fill("fcs3.0");
  await expect(page.locator(".count")).toContainText(" of ");
  const filtered = await shownRows(page);
  expect(filtered).toBeGreaterThan(0);
  expect(filtered).toBeLessThan(count);
  await expect(page.locator(".count")).toHaveText(`${filtered} of ${count}`);
  await page.getByPlaceholder("Filter by name, well or plate").fill("");

  await page.getByRole("button", { name: "Events" }).click();
  await page.getByRole("button", { name: "Events" }).click();
  const events = (await page.locator(".sample-row .col-events").allTextContents()).map((text) =>
    Number(text.replaceAll(",", "")),
  );
  expect(events).toEqual([...events].sort((a, b) => b - a));
});

test("removes a sample, and a closed workspace reopens as it was left", async ({ page }) => {
  const count = await shownRows(page);
  await rows(page).first().click();
  await page.getByRole("button", { name: "Remove from workspace" }).click();
  await expect(rows(page)).toHaveCount(count - 1);

  await page.getByRole("button", { name: "Browser test" }).click();
  await page.getByRole("menuitem", { name: "Close workspace" }).click();
  await expect(page.getByRole("heading", { name: "FlowGo" })).toBeVisible();

  // It is on the recent list, and it comes back with its undo history.
  await page.locator(".recent-open", { hasText: "Browser test" }).click();
  await expect(rows(page)).toHaveCount(count - 1);
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", /^Undo: Remove sample /);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(rows(page)).toHaveCount(count);
});

test("says what went wrong instead of failing silently", async ({ page }) => {
  // A workspace is never replaced by a new one of the same name.
  answerPrompt(page, workspace);
  await page.getByRole("button", { name: "Browser test" }).click();
  await page.getByRole("menuitem", { name: "New workspace…" }).click();
  await expect(page.locator(".toast.error")).toContainText("already exists");
  await page.locator(".toast.error").getByRole("button", { name: "Dismiss" }).click();

  // A file that is not a workspace is refused and the open one stays.
  answerPrompt(page, join(fixtures, "cyflow_cube8_fcs3.0_int16.fcs"));
  await page.keyboard.press("Control+o");
  await expect(page.locator(".toast.error")).toContainText("is not a FlowGo workspace");
  await expect(rows(page).first()).toBeVisible();
});
