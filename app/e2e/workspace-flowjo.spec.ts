import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

// Saving for FlowJo and opening a FlowJo workspace, in the browser against
// the real engine. The .wsp file is one FlowGo writes itself from the
// public FCS files, so no workspace file is kept in the repository.

const here = dirname(fileURLToPath(import.meta.url));
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const workspace = join(scratch, "FlowJo test.flowgo");
const wsp = join(scratch, "For FlowJo.wsp");
const files = ["fortessa_fcs3.0_float_be.fcs", "cytek_xp5_fcs3.0_int24.fcs"];

/** In the browser there are no system dialogs: a path is typed into a prompt. */
function answerPrompt(page: Page, text: string): void {
  page.once("dialog", (dialog) => void dialog.accept(text));
}

/** One engine command, sent the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", {
    headers: { "x-flowgo-dev": "1" },
    data: { command, args },
  });
  const reply = (await response.json()) as { ok: boolean; value: T; error?: { message: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message}`);
  return reply.value;
}

const rows = (page: Page) => page.locator(".sample-row");
const sheet = (page: Page) => page.getByRole("dialog", { name: "Open FlowJo workspace" });

test.describe.configure({ mode: "serial" });

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("saves a workspace with a gate for FlowJo", async ({ page }) => {
  // The tests before this one may have left a workspace open.
  await engine(page, "workspace.close");
  await page.goto("/");

  answerPrompt(page, workspace);
  await page.getByRole("button", { name: "New workspace" }).click();
  await expect(page.getByText("No samples yet")).toBeVisible();
  // Two files by name: the folder also holds a file cut short on purpose,
  // which FlowGo rightly does not take for the file a workspace describes.
  answerPrompt(page, files.map((name) => join(fixtures, name)).join(";"));
  await page.getByRole("button", { name: "Add samples" }).click();
  await page.getByRole("menuitem", { name: "FCS files…", exact: true }).click();
  await expect(rows(page)).toHaveCount(files.length);

  // The interface cannot draw a gate yet, so the engine is asked for one.
  const samples = await engine<{ id: number }[]>(page, "samples.list");
  for (const sample of samples) {
    await engine(page, "gates.add", {
      sample: sample.id,
      name: "Everything above zero",
      gate: { type: "rectangle", x: 0, y: 1, x_range: { min: 0 }, y_range: { min: 0 } },
    });
  }

  // A layout with an overlay of both samples and a text box goes into the file as well.
  const made = await engine<{ ids: number[] }>(page, "layouts.create", { name: "Overlays" });
  await engine(page, "layouts.update", {
    id: made.ids[0],
    layout: {
      name: "Overlays",
      page: { width: 612, height: 792 },
      items: [
        {
          id: 1,
          kind: "plot",
          x: 72,
          y: 72,
          width: 216,
          height: 216,
          x_param: "FSC-A",
          layers: samples.map((sample, at) => ({ sample: sample.id, color: at === 0 ? "#3b6fd4" : "#d43b3b" })),
        },
        // A text box with a line around it, which FlowJo keeps as a StyledText figure.
        { id: 2, kind: "text", x: 320, y: 72, width: 170, height: 48, text: "Both samples\nFSC-A", size: 11, color: "#d43b3b", border: "#336699" },
      ],
    },
  });

  await page.getByRole("button", { name: "FlowJo test" }).click();
  answerPrompt(page, wsp);
  await page.getByRole("menuitem", { name: "Save for FlowJo…" }).click();
  const saved = page.locator(".toast").filter({ hasText: "Saved For FlowJo.wsp for FlowJo" });
  await expect(saved).toContainText("written whole");
});

test("opens the FlowJo workspace, finds its files and imports it with the same counts", async ({ page }) => {
  await page.goto("/");
  const count = files.length;
  await expect(rows(page)).toHaveCount(count);

  await page.getByRole("button", { name: "FlowJo test" }).click();
  answerPrompt(page, wsp);
  await page.getByRole("menuitem", { name: "Open FlowJo workspace…" }).click();

  await expect(sheet(page).getByRole("heading", { name: "For FlowJo" })).toBeVisible();
  await expect(sheet(page)).toContainText(`All ${count} FCS files were found.`);
  await expect(sheet(page).getByRole("option")).toHaveCount(count);
  await expect(sheet(page).getByRole("table")).toContainText("Everything above zero");

  // The open workspace already holds these files, so the import goes into a new one.
  await expect(sheet(page).getByRole("radio", { name: "A new workspace" })).toHaveAttribute("aria-checked", "true");
  await expect(sheet(page)).toContainText("For FlowJo.flowgo");
  await sheet(page).getByRole("button", { name: `Import ${count} samples` }).click();

  await expect(sheet(page)).toContainText(`Imported ${count} samples with ${count} populations.`);
  await expect(sheet(page)).toContainText("Also 1 layout.");
  await expect(sheet(page)).toContainText(
    `${count} of ${count} population counts equal the counts FlowJo stored.`,
  );
  // FlowGo's count stands beside FlowJo's, with a tick.
  await expect(sheet(page).locator("td.same")).toHaveCount(1);
  await sheet(page).getByRole("button", { name: "Done" }).click();
  await expect(sheet(page)).toHaveCount(0);

  await expect(page).toHaveTitle("For FlowJo - FlowGo");
  await expect(rows(page)).toHaveCount(count);
  // The layout came in with its plot, both layers and its text box, and shows on the layouts screen.
  const layouts = await engine<{ name: string; items: { kind: string; layers?: unknown[] }[] }[]>(page, "layouts.list");
  expect(layouts.map((layout) => layout.name)).toEqual(["Overlays"]);
  expect(layouts[0]!.items[0]!.layers).toHaveLength(count);
  expect(layouts[0]!.items[1]).toMatchObject({
    kind: "text",
    x: 320,
    y: 72,
    width: 170,
    height: 48,
    text: "Both samples\nFSC-A",
    size: 11,
    color: "#d43b3b",
    border: "#336699",
  });
  await page.getByRole("button", { name: "Layouts", exact: true }).click();
  const text = page.getByRole("button", { name: /^Text: Both samples/ });
  await expect(text).toBeVisible();
  // The box on the page is FlowJo's box, a pixel to the point.
  const box = await text.boundingBox();
  expect([Math.round(box?.width ?? 0), Math.round(box?.height ?? 0)]).toEqual([170, 48]);
  await page.getByRole("button", { name: "Samples", exact: true }).click();
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute(
    "title",
    "Undo: Import FlowJo workspace For FlowJo (Ctrl+Z)",
  );
});

test("an unchanged import saves as the file FlowJo wrote, and the original is never written over", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "For FlowJo" }).click();
  answerPrompt(page, join(scratch, "Copy for FlowJo"));
  await page.getByRole("menuitem", { name: "Save for FlowJo…" }).click();
  await expect(page.locator(".toast").filter({ hasText: "Saved Copy for FlowJo.wsp" })).toContainText(
    "identical to For FlowJo.wsp",
  );

  await page.getByRole("button", { name: "For FlowJo" }).click();
  answerPrompt(page, wsp);
  await page.getByRole("menuitem", { name: "Save for FlowJo…" }).click();
  await expect(page.locator(".toast.error")).toContainText("FlowGo never writes over it");

  // One undo takes the whole import back.
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(rows(page)).toHaveCount(0);
});

/** Closes the app's window the way the person does; true when it closed. */
async function closeWindow(page: Page): Promise<boolean> {
  return page.evaluate(async () => {
    const hooks = window as unknown as { flowgoRequestClose: () => Promise<void>; flowgoClosed?: boolean };
    hooks.flowgoClosed = false;
    await hooks.flowgoRequestClose();
    return (hooks.flowgoClosed as boolean | undefined) === true;
  });
}

test("closing with changes not saved for FlowJo asks to save them first", async ({ page }) => {
  await page.goto("/");
  const ask = page.getByRole("alertdialog", { name: "Save changes for FlowJo before closing?" });
  // The test before took the import back: bring it back.
  await page.getByRole("button", { name: "Redo" }).click();
  await expect(rows(page)).toHaveCount(files.length);

  const status = page.locator(".statusbar");
  await expect(status).toContainText("Every change is saved");
  // Never saved for FlowJo: every change is in the FlowGo workspace, so it just closes.
  expect(await closeWindow(page)).toBe(true);

  const closeTest = join(scratch, "Close test.wsp");
  await page.getByRole("button", { name: "For FlowJo" }).click();
  answerPrompt(page, closeTest);
  await page.getByRole("menuitem", { name: "Save for FlowJo…" }).click();
  await expect(page.locator(".toast").filter({ hasText: "Saved Close test.wsp" })).toBeVisible();
  await expect(status).toContainText("Saved in FlowGo and for FlowJo");
  // Nothing changed since the save.
  expect(await closeWindow(page)).toBe(true);
  await expect(ask).toBeHidden();

  // A change after the save: the box asks, and Cancel keeps the app open.
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(rows(page)).toHaveCount(0);
  expect(await closeWindow(page)).toBe(false);
  await expect(ask).toBeVisible();
  await ask.getByRole("button", { name: "Cancel" }).click();
  await expect(ask).toBeHidden();
  expect(await page.evaluate(() => (window as unknown as { flowgoClosed?: boolean }).flowgoClosed)).toBe(false);

  // The status bar says the same, and a click on it saves.
  await page.getByRole("button", { name: "Redo" }).click();
  await expect(rows(page)).toHaveCount(files.length);
  const behind = status.getByRole("button", { name: "Not yet saved for FlowJo" });
  await expect(behind).toBeVisible();
  answerPrompt(page, closeTest);
  await behind.click();
  await expect(status).toContainText("Saved in FlowGo and for FlowJo");
  await expect(behind).toBeHidden();
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(rows(page)).toHaveCount(0);
  await expect(behind).toBeVisible();

  // Save… writes the FlowJo file again, offering the last one, then closes.
  await page.getByRole("button", { name: "Redo" }).click();
  await expect(rows(page)).toHaveCount(files.length);
  expect(await closeWindow(page)).toBe(false);
  page.once("dialog", (dialog) => {
    expect(dialog.defaultValue()).toBe(closeTest);
    void dialog.accept(closeTest);
  });
  await ask.getByRole("button", { name: "Save…" }).click();
  await expect(ask).toBeHidden();
  await expect.poll(() => page.evaluate(() => (window as unknown as { flowgoClosed?: boolean }).flowgoClosed)).toBe(true);

  // Installing an update closes FlowGo, so it asks the same, and Cancel installs nothing.
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(rows(page)).toHaveCount(0);
  await page.evaluate(() => {
    (window as unknown as { flowgoUpdate: unknown }).flowgoUpdate = { version: "9.0.1", size: 1000 };
  });
  const installed = () =>
    page.evaluate(() => (window as unknown as { flowgoInstalled?: boolean }).flowgoInstalled === true);
  await status.getByRole("button", { name: /^v\d/ }).click();
  await page.getByRole("button", { name: "Download" }).click();
  await page.getByRole("button", { name: "Install and restart" }).click();
  await ask.getByRole("button", { name: "Cancel" }).click();
  await expect(ask).toBeHidden();
  expect(await installed()).toBe(false);
  await status.getByRole("button", { name: "FlowGo 9.0.1 is ready to install" }).click();
  await page.getByRole("button", { name: "Install and restart" }).click();
  await ask.getByRole("button", { name: "Don't save" }).click();
  await expect.poll(installed).toBe(true);
  await page.getByRole("button", { name: "Redo" }).click();
  await expect(rows(page)).toHaveCount(files.length);

  // Don't save closes as it is.
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(rows(page)).toHaveCount(0);
  expect(await closeWindow(page)).toBe(false);
  await ask.getByRole("button", { name: "Don't save" }).click();
  await expect(ask).toBeHidden();
  expect(await page.evaluate(() => (window as unknown as { flowgoClosed?: boolean }).flowgoClosed)).toBe(true);
  await page.getByRole("button", { name: "Redo" }).click();
  await expect(rows(page)).toHaveCount(files.length);
});
