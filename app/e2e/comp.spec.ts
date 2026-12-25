import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

// The compensation screen against the real engine, on control files made
// here: three stains with known spill and one unstained sample.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const data = join(scratch, "comp-data");
const plates = join(scratch, "comp-plates");
const hidden = join(scratch, "comp-hidden");
const low = join(scratch, "comp-low");
const dim = join(scratch, "comp-dim");
const unnamed = join(scratch, "comp-unnamed");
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

/**
 * Writes a little-endian FCS 3.1 file of 32-bit floats: cells of which 40% carry each of `stains`, from the
 * well of a plate when one is given. With `lost`, every fourth event reads that much less in B1-A. With `bands`,
 * the file says which wavelengths the detectors collect.
 */
function writeControl(
  path: string,
  seed: number,
  stains: number[],
  place?: { plate: string; well: string },
  lost = 0,
  bands: number[] = [],
): void {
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
    if (event % 4 === 0) values[row + 2] = (values[row + 2] ?? 0) - lost;
    values[row + 8] = event;
  }
  const dataLength = values.byteLength;
  const text = (start: number) => {
    let out =
      `|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|${String(start).padStart(8, "0")}` +
      `|$ENDDATA|${String(start + dataLength - 1).padStart(8, "0")}|$BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0` +
      `|$PAR|${NAMES.length}|$TOT|${EVENTS}|$CYT|Test cytometer|`;
    if (place !== undefined) out += `$PLATEID|${place.plate}|$WELLID|${place.well}|`;
    NAMES.forEach((name, at) => {
      const n = at + 1;
      out += `$P${n}B|32|$P${n}E|0,0|$P${n}N|${name}|$P${n}R|262144|`;
      const label = LABELS[at];
      if (label != null) out += `$P${n}S|${label}|`;
      const band = bands[at - 2];
      if (band !== undefined) out += `$P${n}L|488|$P${n}F|BP/${band}/16|`;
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

async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

const undo = (page: Page) => page.getByRole("button", { name: "Undo" });
const savedRows = (page: Page) => page.locator(".comp-saved-row");
const matrixRows = (page: Page) => page.locator(".comp-matrix tbody tr");

async function openScreen(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("menuitem", { name: "Compensation", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Compensation and unmixing" })).toBeVisible();
}

/** Makes a workspace of the files in `folder`, from the start page or with a workspace open. */
async function newWorkspace(page: Page, path: string, folder: string, samples: number): Promise<void> {
  answerPrompt(page, path);
  await page.locator(".topbar .menu").first().getByRole("button").first().click();
  await page.getByRole("menuitem", { name: "New…" }).click();
  await expect(page.getByText("No samples yet")).toBeVisible();
  answerPrompt(page, folder);
  await page.getByRole("button", { name: "Add a folder" }).click();
  await expect(page.locator(".sample-row")).toHaveCount(samples);
}

test.describe.configure({ mode: "serial" });

test.beforeAll(() => {
  mkdirSync(data, { recursive: true });
  writeControl(join(data, "FITC.fcs"), 1, [0]);
  writeControl(join(data, "PE.fcs"), 2, [1]);
  writeControl(join(data, "Tube 3.fcs"), 3, [2]);
  writeControl(join(data, "Unstained.fcs"), 4, []);
  writeControl(join(data, "Mix.fcs"), 5, [0, 1, 2]);
  // Samples with a stain that none of the controls carries.
  mkdirSync(hidden, { recursive: true });
  writeControl(join(hidden, "FITC.fcs"), 40, [0]);
  writeControl(join(hidden, "Unstained.fcs"), 41, []);
  [1, 2, 3].forEach((at) => writeControl(join(hidden, `Tube ${at}.fcs`), 41 + at, [0, 2]));
  // One tube in which part of the cells read below zero.
  mkdirSync(low, { recursive: true });
  writeControl(join(low, "FITC.fcs"), 50, [0]);
  writeControl(join(low, "Unstained.fcs"), 51, []);
  [0, 400].forEach((lost, at) => writeControl(join(low, `Tube ${at + 1}.fcs`), 52 + at, [], undefined, lost));
  // A PE control that shines where PE does not, and a tube that shows PE well.
  mkdirSync(dim, { recursive: true });
  const bands = [520, 576, 600, 625, 675, 780];
  writeControl(join(dim, "FITC.fcs"), 60, [0], undefined, 0, bands);
  writeControl(join(dim, "PE.fcs"), 61, [2], undefined, 0, bands);
  writeControl(join(dim, "Unstained.fcs"), 62, [], undefined, 0, bands);
  writeControl(join(dim, "Tube 1.fcs"), 63, [1], undefined, 0, bands);
  // A plate with a row of unstained wells and a row with one stain, and nothing about it in the names.
  mkdirSync(unnamed, { recursive: true });
  ["A", "B"].forEach((row, at) => {
    for (let column = 1; column <= 6; column++) {
      const well = `${row}0${column}`;
      writeControl(join(unnamed, `${well}.fcs`), 60 + 6 * at + column, at === 0 ? [] : [1], { plate: "P3", well });
    }
  });
  // Two plates of one layout whose names say nothing about the controls.
  mkdirSync(plates, { recursive: true });
  ["P1", "P2"].forEach((plate, at) => {
    [[], [0], [1], [2], [0, 1, 2]].forEach((stains, column) => {
      const well = `A0${column + 1}`;
      writeControl(join(plates, `${plate} ${well}.fcs`), 10 + 10 * at + column, stains, { plate, well });
    });
  });
});

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
  await page.goto("/");
});

test("builds a matrix from picked controls and applies it as one step of undo", async ({ page }) => {
  await newWorkspace(page, workspace, data, 5);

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

test("builds and applies in one click with the controls the names give", async ({ page }) => {
  await newWorkspace(page, join(scratch, "Unmix by names.flowgo"), data, 5);
  await openScreen(page);
  await page.getByRole("button", { name: "Build and apply" }).click();
  await expect(page.locator(".toast", { hasText: "Applied the matrix Compensation to 5 samples" })).toBeVisible();
  // The controls it took are listed with what it found in them, and the tube without a stain's name is not one.
  await expect(page.locator(".comp-control")).toHaveCount(3);
  await expect(page.locator(".comp-control", { hasText: "PE.fcs" })).toContainText("PE, brightest in B2");
  await expect(page.getByRole("heading", { name: "Compensation matrix, saved" })).toBeVisible();
  await expect(page.locator(".comp-stain-quality")).toHaveCount(2);
  await expect(savedRows(page).first()).toContainText("Compensation · 2 stains · 5 samples");
  // The grades stay with the matrix.
  await savedRows(page).first().click();
  await expect(page.locator(".comp-stain-quality")).toHaveCount(2);
  // It was one step.
  await undo(page).click();
  await expect(savedRows(page)).toHaveCount(0);
});

test("asks before a matrix takes away a parameter that gates use", async ({ page }) => {
  await newWorkspace(page, join(scratch, "Lost gates.flowgo"), data, 5);
  await openScreen(page);
  const oneStep = page.getByRole("button", { name: "Build and apply" });
  const box = page.getByRole("alertdialog");
  const applied = page.locator(".toast", { hasText: "Applied the matrix" });
  await oneStep.click();
  await expect(savedRows(page)).toHaveCount(1);

  // Gates on what the matrix gives, in two samples, made behind the page's back.
  const samples = await engine<{ id: number }[]>(page, "samples.list");
  for (const { id } of samples.slice(0, 2)) {
    const names = (await engine<{ name: string }[]>(page, "scales.list", { sample: id })).map((row) => row.name);
    const add = async (name: string, parent: number | null, parameter: string) => {
      const gate = { type: "range", x: names.indexOf(parameter), range: { min: 0 } };
      return (await engine<{ ids: number[] }>(page, "gates.add", { sample: id, name, parent, gate })).ids[0] ?? null;
    };
    const live = await add("Live", null, "Comp-B2-A");
    await add("Inner", live, "FSC-A");
  }
  await page.reload();
  await openScreen(page);
  await oneStep.click();
  // The same controls give the same parameters, so nothing is asked.
  await expect(savedRows(page)).toHaveCount(2);
  await expect(box).toHaveCount(0);

  // Without the PE control there is no Comp-B2-A. The box names the gate, and Cancel stores nothing.
  await page.locator(".comp-control", { hasText: "PE.fcs" }).getByRole("button", { name: /out of the controls/ }).click();
  await oneStep.click();
  await expect(box).toContainText("A gate would show no events");
  await expect(box).toContainText("Live on Comp-B2-A, 2 samples");
  await expect(box).toContainText("1 population that depends on it would be empty too");
  await expect(box.getByRole("button", { name: "Cancel" })).toBeFocused();
  await box.getByRole("button", { name: "Cancel" }).click();
  await expect(box).toHaveCount(0);
  await expect(savedRows(page)).toHaveCount(2);
  await expect(page.getByRole("heading", { name: "Compensation matrix, not saved yet" })).toBeVisible();

  // The built matrix asks again from its own button, and Esc closes only the box.
  await page.getByRole("button", { name: "Apply matrix" }).click();
  await expect(box).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(box).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Compensation and unmixing" })).toBeVisible();

  // A yes goes through, as one step of undo.
  await oneStep.click();
  await box.getByRole("button", { name: "Apply anyway" }).click();
  await expect(applied.last()).toBeVisible();
  await expect(savedRows(page)).toHaveCount(3);
  await undo(page).click();
  await expect(savedRows(page)).toHaveCount(2);

  // Deleting the matrix the samples use asks too.
  await savedRows(page).nth(1).click();
  await page.locator(".comp-actions").getByRole("button", { name: "Delete" }).click();
  await expect(box).toContainText("Live on Comp-B2-A, 2 samples");
  await box.getByRole("button", { name: "Delete anyway" }).click();
  await expect(savedRows(page)).toHaveCount(1);
});

test("unmixes the next plate with a control map of the first", async ({ page }) => {
  const samplesToUnmix = page.getByLabel("Samples to unmix");
  const from = page.getByLabel("Take controls from");
  const oneStep = page.getByRole("button", { name: "Build and apply" });
  const controls = page.locator(".comp-control");
  await newWorkspace(page, join(scratch, "Unmix plates.flowgo"), plates, 10);
  await openScreen(page);

  // Names that say nothing give no controls, and the screen says so.
  await samplesToUnmix.selectOption("plate:P1");
  await oneStep.click();
  await expect(page.locator(".comp-plate")).toContainText("names do not say which are controls");
  await expect(savedRows(page)).toHaveCount(0);

  // The controls of the first plate are picked by hand and kept as a map.
  await page.getByRole("button", { name: "Add controls…" }).click();
  const dialog = page.getByRole("dialog", { name: "Add control samples" });
  for (const well of ["A01", "A02", "A03", "A04"]) {
    await dialog.getByRole("checkbox", { name: new RegExp(`^P1 ${well}`) }).check();
  }
  await dialog.getByRole("button", { name: "Add 4 controls" }).click();
  await page.getByLabel("Use of P1 A01.fcs").selectOption("unstained");
  await page.getByLabel("Stain of P1 A02.fcs").fill("FITC");
  await page.getByLabel("Stain of P1 A03.fcs").fill("PE");
  await page.getByLabel("Stain of P1 A04.fcs").fill("APC");
  await page.getByRole("button", { name: "Keep as control map…" }).click();
  await page.getByLabel("Name of the control map").fill("Three stains");
  await expect(page.locator(".comp-map-form")).toContainText("4 wells with their uses and stains");
  await page.getByRole("button", { name: "Keep", exact: true }).click();
  await expect(from).toHaveValue("map:Three stains");

  // Choosing the second plate brings that plate's own wells in place of the first's.
  await samplesToUnmix.selectOption("plate:P2");
  await expect(controls).toHaveCount(4);
  await expect(controls.first()).toContainText("P2 A01.fcs");
  await expect(controls.first()).toContainText("Well A01 in the control map Three stains.");
  await expect(page.getByLabel("Stain of P2 A04.fcs")).toHaveValue("APC");
  await oneStep.click();
  await expect(page.locator(".toast", { hasText: "Applied the matrix Compensation P2 to 5 samples" })).toBeVisible();
  await expect(savedRows(page)).toHaveCount(1);
  await expect(savedRows(page).first()).toContainText("3 stains · 5 samples");
  await expect(controls.nth(3)).toContainText("APC, brightest in B5");
  await undo(page).click();
  await expect(savedRows(page)).toHaveCount(0);

  // The map outlives the page. Over both plates its wells are not unique, which is said, and nothing is taken.
  await page.reload();
  await openScreen(page);
  await from.selectOption("map:Three stains");
  await expect(page.locator(".comp-plate")).toContainText("A control map is for one plate at a time");
  await expect(controls).toHaveCount(0);
  await samplesToUnmix.selectOption("plate:P1");
  await expect(controls).toHaveCount(4);
  await expect(controls.first()).toContainText("P1 A01.fcs");

  // Deleting a map asks first, because undo does not bring it back.
  await page.getByRole("button", { name: "Delete this control map…" }).click();
  await page.getByRole("button", { name: "Delete it" }).click();
  await expect(from).toHaveValue("");
  await expect(from.locator("optgroup")).toHaveCount(0);
  await expect(controls).toHaveCount(4);

  await page.getByRole("button", { name: "Samples", exact: true }).click();
  await page.getByRole("button", { name: "Unmix plates" }).click();
  await page.getByRole("menuitem", { name: "Close" }).click();
  await expect(page.getByRole("heading", { name: "FlowGo" })).toBeVisible();
});

test("takes the controls from the plate map and asks what it cannot read", async ({ page }) => {
  const path = join(scratch, "Mapped plates.flowgo");
  await newWorkspace(page, path, plates, 10);
  const holds = ["Unstained", "CD3-FITC", "CD4-PE", "Tube three", "CD3 FITC + CD4 PE"];
  const lines = ["P1", "P2"].flatMap((plate) => holds.map((stain, at) => `${plate} A0${at + 1}.fcs\t${stain}`));
  await engine(page, "platemap.apply", { text: ["File name\tStain", ...lines].join("\n") });
  await page.reload();
  await expect(page.locator(".sample-row")).toHaveCount(10);
  // Slow answers, so that a plate is picked while the first proposal is still on its way.
  await page.route("**/api/call", async (route) => {
    if (route.request().postData()?.includes("comp.propose")) await new Promise((done) => setTimeout(done, 400));
    await route.continue();
  });
  await openScreen(page);

  // The list fills by itself, for the plate that is picked, and what cannot be read is asked.
  const controls = page.locator(".comp-control");
  const map = page.locator(".comp-from-map");
  await expect(page.getByLabel("Take controls from")).toHaveValue("plate-map");
  await page.getByLabel("Samples to unmix").selectOption("plate:P1");
  await expect(controls).toHaveCount(4);
  await expect(map).toContainText("Unstained: 2 wells, 1 on other plates");
  await expect(map).toContainText("FITC: 1 well");
  await expect(page.getByLabel("Stain of P1 A03.fcs")).toHaveValue("PE");
  await page.getByLabel("Meaning of Tube three").selectOption("stain");
  await page.getByLabel("Stain of Tube three").fill("APC");
  await page.getByRole("button", { name: "Set", exact: true }).click();
  await expect(page.getByLabel("Stain of P1 A04.fcs")).toHaveValue("APC");
  await expect(map).toContainText("Tube three: APC");

  // A well that was taken out stays out when another answer is given.
  await page.getByRole("button", { name: "Take P2 A01.fcs out of the controls" }).click();
  await map.getByRole("button", { name: "Change" }).click();
  await expect(controls).toHaveCount(3);
  await page.getByLabel("Meaning of Tube three").selectOption("not a control");
  await expect(map).toContainText("Tube three: not a control");
  await expect(controls).toHaveCount(3);

  await page.getByRole("button", { name: "Build and apply" }).click();
  await expect(savedRows(page)).toHaveCount(1);
  await expect(savedRows(page).first()).toContainText("2 stains · 5 samples");
});

test("finds the controls in the cells and leaves them to be confirmed", async ({ page }) => {
  await newWorkspace(page, join(scratch, "Unnamed controls.flowgo"), unnamed, 12);
  await openScreen(page);
  const controls = page.locator(".comp-control");
  const stained = page.locator('.comp-control[data-use="stain"]');
  await page.getByLabel("Take controls from").selectOption("cells");
  await expect(stained).toHaveCount(6);
  await expect(stained.first()).toContainText("B01.fcs");
  await expect(stained.first()).toContainText("of its cells show light that is brightest in B2-A");
  await expect(controls.first()).toContainText("none of the colors that other samples have");
  await expect(page.locator(".comp-plate")).toContainText("cannot be seen this way, so check that they are unstained");

  // One name for all controls of the color.
  await page.getByLabel("Stain of B01.fcs").fill("PE-Cy5");
  await page.getByRole("button", { name: "Name the other 5 controls of this color PE-Cy5 too" }).click();
  await expect(page.getByLabel("Stain of B06.fcs")).toHaveValue("PE-Cy5");

  // With an empty list the one step only fills it. Nothing is stored before the person has seen it.
  while ((await controls.count()) > 0) await controls.first().getByRole("button", { name: /^Take / }).click();
  await page.getByRole("button", { name: "Build and apply" }).click();
  await expect(stained).toHaveCount(6);
  await expect(savedRows(page)).toHaveCount(0);
  await page.getByRole("button", { name: "Build and apply" }).click();
  await expect(savedRows(page)).toHaveCount(1);
});

test("says when the samples carry light that no row explains", async ({ page }) => {
  await newWorkspace(page, join(scratch, "Hidden dye.flowgo"), hidden, 5);
  await openScreen(page);
  await page.getByLabel("Take controls from").selectOption("names");
  await expect(page.locator(".comp-control")).toHaveCount(2);
  await page.getByRole("radio", { name: "Spectral unmixing" }).click();
  // Said before anything is saved, with the detector it shines in.
  await page.getByRole("button", { name: "Build matrix" }).click();
  await expect(page.getByRole("heading", { name: "Unmixing matrix, not saved yet" })).toBeVisible();
  const said = page.locator(".comp-banner", { hasText: "3 of 4 samples carry light that no row of the matrix explains" });
  await expect(said).toContainText("most of it in B5-A");
  // And kept with the matrix.
  await page.getByRole("button", { name: "Build and apply" }).click();
  await expect(page.getByRole("heading", { name: "Unmixing matrix, saved" })).toBeVisible();
  await expect(said).toBeVisible();
  await savedRows(page).first().click();
  await expect(page.locator(".comp-banner", { hasText: "3 of 4 samples carried light that no row explains" })).toBeVisible();
});

test("gives a stain with the wrong color no result and names a better sample", async ({ page }) => {
  await newWorkspace(page, join(scratch, "Wrong color.flowgo"), dim, 4);
  await openScreen(page);
  await page.getByLabel("Take controls from").selectOption("names");
  await expect(page.locator(".comp-control")).toHaveCount(3);
  await page.getByRole("radio", { name: "Spectral unmixing" }).click();
  await page.getByRole("button", { name: "Build and apply" }).click();
  await expect(page.getByRole("heading", { name: "Unmixing matrix, saved" })).toBeVisible();
  const said = page.locator(".comp-banner", { hasText: "PE has no result: its controls have the wrong color" });
  await expect(said).toContainText("brightest in B5-A, while PE shines in B2-A");
  await expect(said).toContainText("These samples show PE well: Tube 1.fcs");
  await expect(page.locator(".comp-stain-quality")).toHaveCount(1);
  // And kept with the matrix.
  await savedRows(page).first().click();
  await expect(page.locator(".comp-banner", { hasText: "PE has no result here" })).toContainText(
    "Build the matrix again with a brighter control",
  );
});

test("names the samples in which cells read below zero", async ({ page }) => {
  await newWorkspace(page, join(scratch, "Below zero.flowgo"), low, 4);
  await openScreen(page);
  await page.getByLabel("Take controls from").selectOption("names");
  await expect(page.locator(".comp-control")).toHaveCount(2);
  await page.getByRole("radio", { name: "Spectral unmixing" }).click();
  await page.getByRole("button", { name: "Build and apply" }).click();
  await expect(page.getByRole("heading", { name: "Unmixing matrix, saved" })).toBeVisible();
  const list = page.locator(".comp-low");
  await expect(page.locator(".comp-banner", { hasText: "part of the cells read below zero in B1-A" })).toHaveCount(1);
  await list.locator("summary").click();
  await expect(list.locator("li")).toHaveText([/^Tube 2\.fcs: 2\d(\.\d)?% of its cells in B1-A$/]);
  // And kept with the matrix.
  await savedRows(page).first().click();
  await expect(page.locator(".comp-banner", { hasText: "part of the cells read below zero in B1-A" })).toContainText(
    "FITC can come out too low",
  );
  await expect(list.locator("summary")).toHaveText("Samples with cells below zero (1)");
});
