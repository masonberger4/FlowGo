import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// t-SNE, UMAP and FlowSOM from the gating tree menu, against the real
// engine: a run adds its parameters to the sample, it is listed, and it can
// be removed.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "embed");
const workspace = join(folder, "Embed test.flowgo");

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

test("t-SNE and FlowSOM runs add parameters to the sample", async ({ page }) => {
  test.setTimeout(120_000);
  mkdirSync(folder, { recursive: true });
  writeSyntheticFcs(join(folder, "A01-Sample_001.fcs"), 5000, 5);
  await engine(page, "workspace.create", { path: workspace });
  const added = await engine<{ added: number[] }>(page, "samples.add", { paths: [join(folder, "A01-Sample_001.fcs")] });
  const sample = added.added[0];
  await page.goto("/");
  await page.getByRole("option", { name: /A01-Sample_001/ }).click();
  await expect(page.getByRole("tree")).toHaveAttribute("aria-busy", "false");

  await page.getByRole("treeitem").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Analyze" }).click();
  await page.getByRole("menuitem", { name: "t-SNE…" }).click();
  const sheet = page.getByRole("dialog", { name: "High-dimensional analysis" });
  await expect(sheet).toBeVisible();
  // Scatter is left out of the suggested parameters.
  await expect(sheet.getByRole("checkbox", { name: "FSC-A" })).not.toBeChecked();
  await sheet.getByLabel("Iterations").fill("300");
  await sheet.getByLabel("Events").fill("800");
  await sheet.getByRole("button", { name: /^Run t-SNE on/ }).click();
  await expect(sheet.locator(".em-done")).toContainText("TSNE_X and TSNE_Y", { timeout: 90_000 });
  await expect(sheet.getByRole("list", { name: "Runs on this sample" }).getByRole("listitem")).toHaveCount(1);

  const names = async () =>
    (await engine<{ name: string }[]>(page, "scales.list", { sample })).map((row) => row.name);
  expect(await names()).toContain("TSNE_Y");

  // FlowSOM on the same sample.
  await sheet.locator(".em-method", { hasText: "FlowSOM" }).click();
  await expect(sheet.getByRole("radio", { name: "FlowSOM" })).toBeChecked();
  await sheet.getByLabel("Grid width").fill("4");
  await sheet.getByLabel("Grid height").fill("4");
  await sheet.getByLabel("Metaclusters").fill("3");
  await sheet.getByRole("button", { name: /^Run FlowSOM on/ }).click();
  await expect(sheet.locator(".em-done")).toContainText("FlowSOM_metacluster", { timeout: 60_000 });
  await expect(sheet.getByRole("list", { name: "Runs on this sample" }).getByRole("listitem")).toHaveCount(2);

  // Removing the t-SNE run takes its parameters away.
  await sheet.getByRole("list", { name: "Runs on this sample" }).getByRole("listitem").first().getByRole("button", { name: "Remove" }).click();
  await expect(sheet.getByRole("list", { name: "Runs on this sample" }).getByRole("listitem")).toHaveCount(1);
  expect(await names()).not.toContain("TSNE_X");

  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
});

test("a Python plugin runs in its own process and adds its parameters", async ({ page }) => {
  test.setTimeout(120_000);
  const pluginFolder = join(scratch, "plugins-test");
  mkdirSync(pluginFolder, { recursive: true });
  writeSyntheticFcs(join(pluginFolder, "A01-Sample_001.fcs"), 2000, 4);
  await engine(page, "workspace.create", { path: join(pluginFolder, "Plugin test.flowgo") });
  const added = await engine<{ added: number[] }>(page, "samples.add", { paths: [join(pluginFolder, "A01-Sample_001.fcs")] });
  const sample = added.added[0];

  // Two plugins: one that halves the events by their first value, one that crashes.
  const { folder: plugins } = await engine<{ folder: string }>(page, "plugins.list");
  mkdirSync(join(plugins, "e2e-split"), { recursive: true });
  writeFileSync(
    join(plugins, "e2e-split", "plugin.json"),
    JSON.stringify({
      name: "E2E split",
      version: "1.0",
      runtime: "python",
      entry: "split.py",
      outputs: [{ name: "Half", kind: "cluster" }],
      options: [{ name: "cut", default: "0.5", choices: ["0.5", "0.25"] }],
    }),
  );
  writeFileSync(
    join(plugins, "e2e-split", "split.py"),
    [
      "import flowgo_plugin as fg",
      "names, rows = fg.read_input()",
      "values = sorted(r[0] for r in rows)",
      "cut = values[int(len(values) * float(fg.option('cut')))]",
      "fg.write_output({'Half': [1 if r[0] < cut else 2 for r in rows]})",
    ].join("\n"),
  );
  mkdirSync(join(plugins, "e2e-crash"), { recursive: true });
  writeFileSync(
    join(plugins, "e2e-crash", "plugin.json"),
    JSON.stringify({ name: "E2E crash", runtime: "python", entry: "crash.py", outputs: [{ name: "Never" }] }),
  );
  writeFileSync(join(plugins, "e2e-crash", "crash.py"), "raise SystemExit('plugin gave up')\n");

  await page.goto("/");
  await page.getByRole("option", { name: /A01-Sample_001/ }).click();
  await expect(page.getByRole("tree")).toHaveAttribute("aria-busy", "false");
  await page.getByRole("treeitem").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Analyze" }).click();
  await page.getByRole("menuitem", { name: "Plugins…" }).click();
  const sheet = page.getByRole("dialog", { name: "High-dimensional analysis" });
  await expect(sheet.getByRole("radio", { name: "Plugin" })).toBeChecked();

  // The crash is reported and nothing is added.
  await sheet.getByRole("combobox", { name: "Plugin" }).selectOption("e2e-crash");
  await sheet.getByRole("button", { name: /^Run E2E crash on/ }).click();
  await expect(sheet.locator(".em-problem")).toContainText("plugin gave up", { timeout: 60_000 });

  await sheet.getByRole("combobox", { name: "Plugin" }).selectOption("e2e-split");
  await sheet.getByRole("combobox", { name: "cut" }).selectOption("0.25");
  await sheet.getByRole("button", { name: /^Run E2E split on/ }).click();
  await expect(sheet.locator(".em-done")).toContainText("Half", { timeout: 60_000 });
  await expect(sheet.getByRole("list", { name: "Runs on this sample" }).getByRole("listitem")).toHaveCount(1);
  await expect(sheet.getByRole("list", { name: "Runs on this sample" })).toContainText("E2E split");
  const rows = await engine<{ name: string }[]>(page, "scales.list", { sample });
  expect(rows.map((row) => row.name)).toContain("Half");
});
