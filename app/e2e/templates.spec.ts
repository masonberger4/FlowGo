import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";

// Workspace templates, against the real engine: saving the open
// workspace's group and its gates as a template, starting a new workspace
// from it, and adding samples that join the group with its gates.

const here = dirname(fileURLToPath(import.meta.url));
/** The public FCS files of the reader's tests. */
const fixtures = resolve(here, "../../crates/flowgo-fcs/tests/data/public");
const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const workspace = join(scratch, "Template source.flowgo");
const template = join(scratch, "Fortessa panel.flowgot");
const fresh = join(scratch, "From template.flowgo");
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
}

const group = (page: Page, name: string) =>
  page.getByRole("listbox", { name: "Groups" }).getByRole("option", { name });

/** Answers the browser prompts that stand in for file dialogs, in order. */
function answer(page: Page, paths: string[]) {
  const queue = [...paths];
  page.on("dialog", (dialog) => void dialog.accept(queue.shift() ?? ""));
}

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("a template carries a group and its gates to a new workspace", async ({ page }) => {
  await engine(page, "workspace.create", { path: workspace });
  const added = await engine<{ added: number[] }>(page, "samples.add", { paths: [join(fixtures, FORTESSA)] });
  const made = await engine<{ ids: number[] }>(page, "groups.create", {
    name: "Fortessa",
    criteria: [{ keyword: "name", test: "contains", value: "fortessa" }],
  });
  await engine(page, "gates.add", {
    sample: added.added[0],
    name: "Cells",
    gate: { type: "polygon", x: 0, y: 1, vertices: [[0, 0], [100000, 0], [100000, 100000], [0, 100000]] },
  });
  await engine(page, "groups.apply", { group: made.ids[0], from: added.added[0] });
  await page.goto("/");

  answer(page, [template, template, fresh]);
  await page.getByRole("button", { name: "Template source" }).click();
  await page.getByRole("menuitem", { name: "Save as template…" }).click();
  await expect(page.locator(".toast", { hasText: "Saved a template with 1 group, 1 gate" })).toBeVisible();

  await page.getByRole("button", { name: "Template source" }).click();
  await page.getByRole("menuitem", { name: "New workspace from template…" }).click();
  await expect(page.getByRole("button", { name: "From template" })).toBeVisible();
  await expect(page.locator(".toast", { hasText: "New workspace with 1 group, 1 gate" })).toBeVisible();

  // Samples added later join the group and get its gate.
  await engine(page, "samples.add", { paths: [fixtures] });
  await page.reload();
  await expect(group(page, "Fortessa").locator(".group-count")).toHaveText("1");
  const groups = await engine<Group[]>(page, "groups.list");
  const fortessa = groups.find((row) => row.name === "Fortessa");
  expect(fortessa?.members.length).toBe(1);
  expect(fortessa?.gates).toBe(1);
});
