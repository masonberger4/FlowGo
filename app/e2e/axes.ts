// Changes the plot's axes the way a person does: from the axis titles.

import { expect, type Page } from "@playwright/test";

export const axisTitle = (page: Page, side: "X" | "Y") =>
  page.getByRole("button", { name: new RegExp(`^${side} axis title: `) });

/** Finds a parameter by its name and puts it on an axis. */
export async function pickAxis(page: Page, side: "X" | "Y", name: string): Promise<void> {
  await axisTitle(page, side).click();
  await page.getByRole("combobox", { name: `Find ${side} axis parameter` }).fill(name);
  const list = page.getByRole("listbox", { name: `${side} axis parameter` });
  // The hover text is the whole name, "B530-A · CD3 FITC", so "B530-A" is not "Comp-B530-A".
  await list.locator(`[role="option"][title="${name}"], [role="option"][title^="${name} · "]`).click();
  await expect(list).toBeHidden();
}

/** Opens the editor of an axis's scale. */
export async function openScale(page: Page, side: "X" | "Y"): Promise<void> {
  await axisTitle(page, side).click();
  await page.getByRole("button", { name: `${side} axis scale` }).click();
}
