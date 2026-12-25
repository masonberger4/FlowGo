import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// Overlays by condition, against the real engine: from a plate map to a
// page of overlays in one step, and undone in one.

const folder = join(process.env.FLOWGO_E2E_DIR ?? "", "overlays");

/** One command sent straight to the engine, the way the interface sends it. */
async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

interface Layout {
  name: string;
  items: { kind: string; text?: string; layers?: { color: string; label: string }[] }[];
}

test("a plate map becomes a page of overlays", async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
  mkdirSync(folder, { recursive: true });
  const files = ["A01", "A02", "A03", "A04", "A05"].map((well) => join(folder, `${well}-well.fcs`));
  files.forEach((path, index) => writeSyntheticFcs(path, 1500, 91 + index));
  await engine(page, "workspace.create", { path: join(folder, "Overlays test.flowgo") });
  await engine(page, "samples.add", { paths: files });
  await page.goto("/");
  await expect(page.getByText("A01-well.fcs").first()).toBeVisible();
  await page.getByRole("button", { name: "Layouts", exact: true }).click();

  // Without a plate map the dialog leads to one.
  const dialog = page.getByRole("dialog", { name: "Overlays by condition" });
  await page.getByRole("button", { name: "Overlays by condition…" }).click();
  await expect(dialog.getByRole("button", { name: "Make layout" })).toBeDisabled();
  await dialog.getByRole("button", { name: "Plate map…" }).click();
  const map = page.getByRole("dialog", { name: "Plate map" });
  await map.getByLabel("Plate map text").fill("Well\tCells\tStain\nA1\tHeLa\tIgG\nA2\tHeLa\tHER2\nA3\tK562\tIgG\nA4\tK562\tHER2\n");
  await map.getByRole("button", { name: "Apply" }).click();
  await expect(map).toHaveCount(0);

  await page.getByRole("button", { name: "Overlays by condition…" }).click();
  await dialog.getByLabel("A curve for each").selectOption("Stain");
  await dialog.getByLabel("A plot for each").selectOption("Cells");
  await dialog.getByLabel("Control", { exact: true }).selectOption("IgG");
  await dialog.getByRole("button", { name: "Make layout" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole("listbox", { name: "Layouts" }).getByRole("option")).toHaveCount(1);
  await expect(page.getByRole("button", { name: /^Plot \d+:/ })).toHaveCount(2);
  await page.getByRole("button", { name: "Details" }).click();
  await expect(page.getByText(/1 sample without a value for Stain or Cells/)).toBeVisible();

  const [layout] = await engine<Layout[]>(page, "layouts.list");
  const plots = layout?.items.filter((item) => item.kind === "plot") ?? [];
  expect(plots.map((plot) => plot.layers?.map((layer) => layer.label))).toEqual([
    ["IgG", "HER2"],
    ["IgG", "HER2"],
  ]);
  expect(plots[0]?.layers?.map((layer) => layer.color)).toEqual(plots[1]?.layers?.map((layer) => layer.color));

  await engine(page, "history.undo");
  expect(await engine<Layout[]>(page, "layouts.list")).toEqual([]);
});
