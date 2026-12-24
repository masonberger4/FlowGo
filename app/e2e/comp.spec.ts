import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

// The compensation screen against the real engine, on control files made
// here: three stains with known spill and one unstained sample.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const data = join(scratch, "comp-data");
const workspace = join(scratch, "Compensation test.flowgo");

const NAMES = ["FSC-A", "SSC-A", "B1-A", "B2-A", "B3-A", "B4-A", "B5-A", "B6-A", "Time"];
const LABELS: (string | null)[] = [null, null, "FITC-A", "PE-A", null, null, null, null, null];
const GLOW = [0.5, 0.6, 1.0, 0.8, 0.3, 0.1];
/** Row `i` is what stain `i` looks like in the six detectors. */
const DYES = [
  [1.0, 0.35, 0.1, 0.02, 0.0, 0.0],
  [0.04, 1.0, 0.5, 0.15, 0.03, 0.0],
  [0.0, 0.0, 0.02, 0.2, 1.0, 0.45],
];
const EVENTS = 4000;

/** Repeatable random numbers. */
function random(seed: number): { unit: () => number; normal: () => number } {
  let state = seed >>> 0;
  const unit = () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return (((t ^ (t >>> 14)) >>> 0) + 0.5) / 4294967296;
  };
  return { unit, normal: () => Math.sqrt(-2 * Math.log(unit())) * Math.cos(2 * Math.PI * unit()) };
}

/** Writes a little-endian FCS 3.1 file of 32-bit floats: cells of which 40% carry each of `stains`. */
function writeControl(path: string, seed: number, stains: number[]): void {
  const { unit, normal } = random(seed);
  const values = new Float32Array(EVENTS * NAMES.length);
  for (let event = 0; event < EVENTS; event++) {
    const debris = unit() < 0.08;
    const own = (debris ? 0.15 : 1) * Math.exp(Math.log(300) + 0.35 * normal());
    const amounts = DYES.map((_, stain) =>
      !debris && stains.includes(stain) && unit() < 0.4 ? 15000 * Math.exp(0.4 * normal()) : 0,
    );
    const row = event * NAMES.length;
    values[row] = debris ? 4000 + 1200 * normal() : 50000 + 6000 * normal();
    values[row + 1] = debris ? 2500 + 800 * normal() : 30000 + 4500 * normal();
    for (let detector = 0; detector < GLOW.length; detector++) {
      let clean = own * (GLOW[detector] ?? 0);
      DYES.forEach((dye, stain) => {
        clean += (amounts[stain] ?? 0) * (dye[detector] ?? 0);
      });
      values[row + 2 + detector] = clean + (10 + 0.02 * clean) * normal();
    }
    values[row + 8] = event;
  }
  const dataLength = values.byteLength;
  const text = (start: number) => {
    let out =
      `|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|${String(start).padStart(8, "0")}` +
      `|$ENDDATA|${String(start + dataLength - 1).padStart(8, "0")}|$BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0` +
      `|$PAR|${NAMES.length}|$TOT|${EVENTS}|$CYT|Test cytometer|`;
    NAMES.forEach((name, at) => {
      const n = at + 1;
      out += `$P${n}B|32|$P${n}E|0,0|$P${n}N|${name}|$P${n}R|262144|`;
      const label = LABELS[at];
      if (label != null) out += `$P${n}S|${label}|`;
    });
    return out;
  };
  const start = 58 + text(0).length;
  const body = text(start);
  const pad = (n: number) => String(n).padStart(8, " ");
  const header = `FCS3.1    ${pad(58)}${pad(58 + body.length - 1)}${pad(start)}${pad(start + dataLength - 1)}${pad(0)}${pad(0)}`;
  writeFileSync(path, Buffer.concat([Buffer.from(header + body, "latin1"), Buffer.from(values.buffer)]));
}

/** In the browser there are no system dialogs: a path is typed into a prompt. */
function answerPrompt(page: Page, text: string): void {
  page.once("dialog", (dialog) => void dialog.accept(text));
}

const undo = (page: Page) => page.getByRole("button", { name: "Undo" });
const savedRows = (page: Page) => page.locator(".comp-saved-row");
const matrixRows = (page: Page) => page.locator(".comp-matrix tbody tr");

async function openScreen(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "Compensation", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Compensation and unmixing" })).toBeVisible();
}

test.describe.configure({ mode: "serial" });

test.beforeAll(() => {
  mkdirSync(data, { recursive: true });
  writeControl(join(data, "FITC.fcs"), 1, [0]);
  writeControl(join(data, "PE.fcs"), 2, [1]);
  writeControl(join(data, "Tube 3.fcs"), 3, [2]);
  writeControl(join(data, "Unstained.fcs"), 4, []);
  writeControl(join(data, "Mix.fcs"), 5, [0, 1, 2]);
});

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
  await page.goto("/");
});

test("builds a matrix from picked controls and applies it as one step of undo", async ({ page }) => {
  // From the top bar, which works whether or not a workspace is open already.
  answerPrompt(page, workspace);
  await page.locator(".topbar .menu").first().getByRole("button").first().click();
  await page.getByRole("menuitem", { name: "New…" }).click();
  await expect(page.getByText("No samples yet")).toBeVisible();
  answerPrompt(page, data);
  await page.getByRole("button", { name: "Add a folder" }).click();
  await expect(page.locator(".sample-row")).toHaveCount(5);

  await openScreen(page);
  await expect(page.getByRole("heading", { name: "Build a matrix from your controls" })).toBeVisible();
  const build = page.getByRole("button", { name: "Build matrix" });
  await expect(build).toBeDisabled();

  // Pick the controls. Their uses are guessed from their names and can be changed.
  await page.getByRole("button", { name: "Add controls…" }).click();
  const dialog = page.getByRole("dialog", { name: "Add control samples" });
  for (const name of ["FITC.fcs", "PE.fcs", "Tube 3.fcs", "Unstained.fcs"]) {
    await dialog.getByRole("checkbox", { name: new RegExp(`^${name.replace(".", "\\.")}`) }).check();
  }
  await dialog.getByRole("button", { name: "Add 4 controls" }).click();
  await expect(page.locator(".comp-control")).toHaveCount(4);
  await expect(page.getByLabel("Use of Unstained.fcs")).toHaveValue("unstained");
  await expect(page.getByLabel("Use of PE.fcs")).toHaveValue("stain");
  await page.getByLabel("Stain of Tube 3.fcs").fill("APC");
  // A conventional instrument gets compensation, and the detectors can be picked by name.
  await expect(page.getByRole("radio", { name: "Compensation" })).toBeChecked();
  await expect(page.getByLabel("Detector of PE.fcs").locator("option")).toHaveCount(7);

  await build.click();
  await expect(page.getByRole("heading", { name: "Compensation matrix, not saved yet" })).toBeVisible();
  await expect(page.locator(".comp-result-head")).toContainText("3 stains over 3 detectors");
  await expect(page.locator(".comp-control").nth(1)).toContainText("PE, brightest in B2");
  await expect(page.locator(".comp-control").nth(2)).toContainText("APC, brightest in B5");
  await expect(page.locator(".comp-control").nth(3)).toContainText("Unstained, the reference for the stains");
  // Every stain says how good its control is.
  await expect(page.locator(".comp-stain-quality")).toHaveCount(3);
  await expect(page.locator(".comp-stain-quality").first()).toContainText(/FITC: good control, stain index \d+/);
  // One line per stain and one for the unstained control, and the same numbers in the table.
  await expect(page.locator(".comp-line")).toHaveCount(4);
  await expect(matrixRows(page)).toHaveCount(3);
  await expect(matrixRows(page).nth(0).locator("td").first()).toHaveText("100");
  const spill = Number(await matrixRows(page).nth(0).locator("td").nth(1).innerText());
  expect(spill).toBeGreaterThan(32);
  expect(spill).toBeLessThan(38);

  // A change to the controls makes the preview stale, and it cannot be applied until it is built again.
  await page.getByLabel("Stain of Tube 3.fcs").fill("APC-Cy7");
  await expect(page.getByRole("button", { name: "Apply matrix" })).toBeDisabled();
  await page.getByRole("button", { name: "Build matrix" }).click();
  await expect(page.locator(".comp-control").nth(2)).toContainText("APC-Cy7, brightest in B5");

  // Nothing was stored so far.
  await expect(savedRows(page)).toHaveCount(0);
  await page.getByRole("button", { name: "Apply matrix" }).click();
  await expect(page.locator(".toast", { hasText: "Applied the matrix Compensation to 5 samples" })).toBeVisible();
  await expect(undo(page)).toHaveAttribute("title", "Undo: Apply matrix Compensation to 5 samples (Ctrl+Z)");
  await expect(savedRows(page)).toHaveCount(1);
  await expect(savedRows(page).first()).toContainText("Compensation · 3 stains · 5 samples");
  await expect(page.locator(".comp-result-head")).toContainText("Used by 5 samples of 5");

  // One undo takes the matrix away again, and redo brings it back.
  await undo(page).click();
  await expect(savedRows(page)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Apply matrix" })).toBeEnabled();
  await page.getByRole("button", { name: "Redo" }).click();
  await expect(savedRows(page)).toHaveCount(1);
});

test("unmixes with autofluorescence from a stored matrix's controls", async ({ page }) => {
  // The matrix is in the workspace, so it is there after the page is loaded again.
  await expect(page.locator(".sample-row")).toHaveCount(5);
  await openScreen(page);
  await expect(savedRows(page)).toHaveCount(1);
  await savedRows(page).first().click();
  await expect(page.getByRole("heading", { name: "Compensation", exact: true })).toBeVisible();
  await expect(matrixRows(page)).toHaveCount(3);

  // Its controls come back with their uses, to build another matrix from them.
  await page.getByRole("button", { name: "Start again from its controls" }).click();
  await expect(page.locator(".comp-control")).toHaveCount(4);
  await expect(page.getByLabel("Stain of Tube 3.fcs")).toHaveValue("APC-Cy7");
  await expect(page.getByLabel("Use of Unstained.fcs")).toHaveValue("unstained");

  await page.getByRole("radio", { name: "Spectral unmixing" }).click();
  await expect(page.getByLabel("Find and remove autofluorescence")).toBeChecked();
  await page.getByRole("button", { name: "Build matrix" }).click();
  await expect(page.getByRole("heading", { name: "Unmixing matrix, not saved yet" })).toBeVisible();
  await expect(page.locator(".comp-glow-line")).toContainText(/Autofluorescence: \d signatures? found in/);
  await expect(page.locator(".comp-result-head")).toContainText(/3 stains and \d autofluorescence signatures? over 6 detectors/);
  await expect(matrixRows(page).last()).toContainText(/AF \d/);

  // Hovering a detector lists every signal's share there.
  const chart = page.locator(".comp-chart-frame svg");
  const box = await chart.boundingBox();
  if (box === null) throw new Error("The chart has no box.");
  await page.mouse.move(box.x + 46, box.y + 60);
  await expect(page.locator(".comp-tip")).toContainText("B1-A");
  await expect(page.locator(".comp-tip")).toContainText("FITC");

  // Saved without giving it to any sample, then deleted, and undo brings it back.
  await page.getByLabel("Name of the matrix").fill("Panel A");
  await page.getByLabel("Samples to apply to").selectOption("none");
  await page.getByRole("button", { name: "Save matrix" }).click();
  await expect(page.locator(".toast", { hasText: "Saved the matrix Panel A" })).toBeVisible();
  await expect(savedRows(page)).toHaveCount(2);
  await expect(page.locator(".comp-result-head")).toContainText("No sample uses it");

  await page.getByRole("button", { name: "Apply to all samples" }).click();
  await expect(page.locator(".comp-result-head")).toContainText("Used by 5 samples of 5");
  await expect(savedRows(page).first()).toContainText("not in use");

  await page.getByRole("button", { name: "Delete" }).click();
  await expect(savedRows(page)).toHaveCount(1);
  await undo(page).click();
  await expect(savedRows(page)).toHaveCount(2);

  // Back to the samples, and the workspace is closed for the tests that follow.
  await page.getByRole("button", { name: "Samples", exact: true }).click();
  await expect(page.locator(".sample-row")).toHaveCount(5);
  await page.getByRole("button", { name: "Compensation test" }).click();
  await page.getByRole("menuitem", { name: "Close" }).click();
  await expect(page.getByRole("heading", { name: "FlowGo" })).toBeVisible();
});
