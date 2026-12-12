import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

// Sample groups, against the real engine: making a group with a rule,
// narrowing the sample list to it, applying gates to it, renaming and
// removing it.

const here = dirname(fileURLToPath(import.meta.url));
/** The public FCS files of the reader's tests. */
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const workspace = join(scratch, "Groups test.flowgo");
const FORTESSA = "fortessa_fcs3.0_float_be.fcs";

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

interface Group {
  id: number;
  name: string;
  members: number[];
  gates: number;
  synchronized: boolean;
}

const groups = (page: Page) => page.getByRole("listbox", { name: "Groups" });
const group = (page: Page, name: string) => groups(page).getByRole("option", { name });
const sampleRows = (page: Page) => page.getByRole("listbox", { name: "Sample list" }).getByRole("option");

test.describe.configure({ mode: "serial" });

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("a group made with a rule narrows the sample list to its samples", async ({ page }) => {
  // A workspace of its own, whatever the tests before left open.
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [fixtures] });
  await page.goto("/");

  // count() does not wait, so wait for the list to fill before reading it.
  await expect(sampleRows(page).nth(1)).toBeVisible();
  const all = await sampleRows(page).count();
  expect(all).toBeGreaterThan(1);
  await expect(group(page, "All Samples")).toHaveAttribute("aria-selected", "true");

  await page.getByRole("button", { name: "New group" }).click();
  await page.getByLabel("Group name").fill("Fortessa");
  await page.getByLabel("Text to match").fill("FORTESSA");
  await page.getByRole("button", { name: "Create group" }).click();

  await expect(group(page, "Fortessa")).toHaveAttribute("aria-selected", "true");
  await expect(group(page, "Fortessa").locator(".group-count")).toHaveText("1");
  await expect(sampleRows(page)).toHaveCount(1);
  await expect(sampleRows(page).first()).toContainText(FORTESSA);

  await group(page, "All Samples").click();
  await expect(sampleRows(page)).toHaveCount(all);

  // The same name again is refused, and says why.
  await page.getByRole("button", { name: "New group" }).click();
  await page.getByLabel("Group name").fill("fortessa");
  await page.getByRole("button", { name: "Create group" }).click();
  await expect(page.locator(".toast", { hasText: "already a group named" })).toBeVisible();
});

test("the gates of the sample in focus are applied to a group, which is renamed and removed", async ({ page }) => {
  const samples = await engine<{ id: number; name: string }[]>(page, "samples.list");
  const sample = samples.find((row) => row.name === FORTESSA)?.id;
  await engine(page, "gates.add", {
    sample,
    name: "Cells",
    gate: { type: "polygon", x: 0, y: 1, vertices: [[0, 0], [100000, 0], [100000, 100000], [0, 100000]] },
  });
  await page.goto("/");
  await sampleRows(page).filter({ hasText: FORTESSA }).click();
  await expect(page.getByRole("tree")).toContainText("Cells");

  await group(page, "Fortessa").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Apply the gates of the sample in focus" }).click();
  await expect(page.locator(".toast", { hasText: "Applied these gates to Fortessa" })).toBeVisible();
  await expect(group(page, "Fortessa").locator(".group-gates")).toBeVisible();
  const listed = await engine<Group[]>(page, "groups.list");
  expect(listed.map((row) => [row.name, row.members.length, row.gates])).toEqual([["Fortessa", 1, 1]]);

  await group(page, "Fortessa").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Synchronize gates" }).click();
  await expect(page.locator(".toast", { hasText: "Gates of Fortessa are synchronized" })).toBeVisible();
  await expect(group(page, "Fortessa").locator(".group-gates", { hasText: "sync" })).toBeVisible();
  expect((await engine<Group[]>(page, "groups.list"))[0]?.synchronized).toBe(true);
  await group(page, "Fortessa").click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Stop synchronizing gates" })).toBeVisible();
  await page.keyboard.press("Escape");

  await group(page, "Fortessa").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Rename" }).click();
  await page.getByLabel("Group name").fill("Reference");
  await page.getByRole("button", { name: "Rename", exact: true }).click();
  await expect(group(page, "Reference")).toBeVisible();

  await group(page, "Reference").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Remove the group" }).click();
  await expect(group(page, "Reference")).toHaveCount(0);
  await expect(group(page, "All Samples")).toHaveAttribute("aria-selected", "true");
  expect(await engine<Group[]>(page, "groups.list")).toEqual([]);

  await engine(page, "workspace.close");
});
