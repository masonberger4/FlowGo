import { expect, type Page, test } from "@playwright/test";

// Updating FlowGo, with a stand-in for the release page (src/host/dev.ts):
// the real check and download are tested in crates/flowgo-update.

interface Hooks {
  flowgoUpdate?: { version: string; size: number } | "offline";
  flowgoDownload?: (onProgress: (received: number) => void) => Promise<void>;
  flowgoInstalled?: boolean;
  /** Ends the download, with a reason when it fails. */
  finish?: (error?: string) => void;
}

const SIZE = 12 << 20;
const status = (page: Page) => page.locator(".statusbar");

async function publish(page: Page, update: Hooks["flowgoUpdate"]) {
  await page.addInitScript(
    ({ update, half }) => {
      const hooks = window as unknown as Hooks;
      hooks.flowgoUpdate = update;
      hooks.flowgoDownload = (onProgress) =>
        new Promise((resolve, reject) => {
          onProgress(half);
          hooks.finish = (error) => (error === undefined ? resolve() : reject(new Error(error)));
        });
    },
    { update, half: SIZE / 2 },
  );
}

const finish = (page: Page, error?: string) =>
  page.evaluate((error) => (window as unknown as Hooks).finish?.(error), error);

test("a newer version is offered, downloaded and installed", async ({ page }) => {
  await publish(page, { version: "9.0.1", size: SIZE });
  await page.goto("/");
  await status(page).getByRole("button", { name: "Update to FlowGo 9.0.1" }).click();
  const dialog = page.getByRole("dialog", { name: "FlowGo 9.0.1 is available" });
  await expect(dialog).toContainText("The download is 12 MB");

  // A download that fails says so and can be tried again.
  await dialog.getByRole("button", { name: "Download" }).click();
  await finish(page, "The connection was lost.");
  await expect(dialog.getByRole("alert")).toHaveText("The connection was lost.");

  // It goes on while the dialog is hidden.
  await dialog.getByRole("button", { name: "Download" }).click();
  await expect(dialog.getByRole("progressbar")).toHaveAttribute("value", String(SIZE / 2));
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await dialog.getByRole("button", { name: "Hide" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(status(page)).toContainText("Downloading FlowGo 9.0.1");
  await finish(page);
  await status(page).getByRole("button", { name: "FlowGo 9.0.1 is ready to install" }).click();

  // Nothing is installed before it is asked for.
  const installed = () => page.evaluate(() => (window as unknown as Hooks).flowgoInstalled === true);
  expect(await installed()).toBe(false);
  await dialog.getByRole("button", { name: "Install and restart" }).click();
  await expect.poll(installed).toBe(true);
});

test("the latest version says so when asked", async ({ page }) => {
  await page.goto("/");
  await status(page).getByRole("button", { name: /^v\d/ }).click();
  const dialog = page.getByRole("dialog", { name: "FlowGo is up to date" });
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
});

test("without a connection only a check that was asked for complains", async ({ page }) => {
  await publish(page, "offline");
  await page.goto("/");
  await expect(status(page).getByRole("button", { name: /^v\d/ })).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);

  await page.getByRole("button", { name: "No workspace" }).click();
  await page.getByRole("menuitem", { name: "Check for updates…" }).click();
  const dialog = page.getByRole("dialog", { name: "Could not check for updates" });
  await expect(dialog.getByRole("alert")).toContainText("could not be reached");
  await page.evaluate(() => {
    (window as unknown as Hooks).flowgoUpdate = undefined;
  });
  await dialog.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByRole("dialog", { name: "FlowGo is up to date" })).toBeVisible();
});
