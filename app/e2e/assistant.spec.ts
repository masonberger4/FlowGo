import { mkdirSync } from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { writeSyntheticFcs } from "./synthetic";

// The Assistant, against the real engine: a made-up model server whose tool
// call FlowGo runs, and an agent that works FlowGo through the tool server.

const scratch = process.env.FLOWGO_E2E_DIR ?? "";
const folder = join(scratch, "assistant");
const workspace = join(folder, "Agent test.flowgo");

async function engine<T>(page: Page, command: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await page.request.post("/api/call", { headers: { "x-flowgo-dev": "1" }, data: { command, args } });
  const reply = (await response.json()) as { ok: boolean; value?: T; error?: { message?: string } };
  if (!reply.ok) throw new Error(`${command}: ${reply.error?.message ?? "the engine refused"}`);
  return reply.value as T;
}

/** A model server that answers each request with the next canned answer. */
async function fakeModel(answers: unknown[]): Promise<{ server: Server; url: string }> {
  const server = createServer((request, response) => {
    request.resume();
    request.on("end", () => {
      const body = JSON.stringify(answers.shift() ?? { choices: [{ message: { role: "assistant", content: "?" } }] });
      response.writeHead(200, { "Content-Type": "application/json", "Content-Length": Buffer.byteLength(body) });
      response.end(body);
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  return { server, url: `http://127.0.0.1:${(server.address() as AddressInfo).port}/v1` };
}

const rectangle = { type: "rectangle", x: 0, y: 1, x_range: {}, y_range: {} };

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => {
    throw error;
  });
});

test("the assistant's steps happen in the workspace, from the panel and from an agent", async ({ page }) => {
  mkdirSync(folder, { recursive: true });
  const file = join(folder, "A01-cells.fcs");
  writeSyntheticFcs(file, 5000, 7);
  await engine(page, "workspace.create", { path: workspace });
  await engine(page, "samples.add", { paths: [file] });
  const [sample] = await engine<{ id: number }[]>(page, "samples.list");

  const model = await fakeModel([
    {
      choices: [
        {
          message: {
            role: "assistant",
            content: null,
            tool_calls: [
              {
                id: "c1",
                type: "function",
                function: { name: "add_gate", arguments: JSON.stringify({ sample: sample?.id, name: "Panel gate", gate: rectangle }) },
              },
            ],
          },
        },
      ],
    },
    { choices: [{ message: { role: "assistant", content: "I drew a gate called Panel gate." } }] },
  ]);
  try {
    await engine(page, "assistant.set", { mode: "direct", chat_url: model.url, model: "qwen", server_enabled: false });
    await page.goto("/");
    await page.getByRole("button", { name: "Assistant", exact: true }).click();
    const panel = page.getByRole("complementary", { name: "Assistant" });
    await panel.getByRole("textbox", { name: "Message to the assistant" }).fill("Gate everything on the first sample.");
    await panel.getByRole("button", { name: "Send" }).click();
    await expect(panel.getByText("I drew a gate called Panel gate.")).toBeVisible();
    await expect(panel.locator(".assistant-step", { hasText: "Drew a gate" })).toBeVisible();
    const tree = await engine<{ populations: { name: string }[] }>(page, "gates.tree", { sample: sample?.id });
    expect(tree.populations.map((p) => p.name)).toContain("Panel gate");
  } finally {
    model.server.close();
  }

  // An agent on the tool server: its edit reaches the open window by itself.
  const port = 4300 + Math.floor(Math.random() * 600);
  const view = await engine<{ settings: { token: string } }>(page, "assistant.set", { server_enabled: true, port });
  const panel = page.getByRole("complementary", { name: "Assistant" });
  await panel.getByRole("button", { name: "Settings" }).click();
  await expect(panel.getByText(`Listening at http://127.0.0.1:${port}/mcp`)).toBeVisible();
  await expect(panel.getByText(`Bearer ${view.settings.token}`)).toBeVisible();
  // The skills, as files for an agent with a folder of its own.
  await expect(panel.getByRole("listitem").filter({ hasText: "Gate a plate" })).toBeVisible();
  const skills = await panel.locator(".assistant-skills > li").count();
  page.once("dialog", (dialog) => void dialog.accept(folder));
  await panel.getByRole("button", { name: "Save skill files…" }).click();
  await expect(page.getByText(`Saved ${skills} skills in `)).toBeVisible();
  await panel.getByRole("button", { name: "Settings" }).click();

  const before = await engine<{ revision: number }>(page, "workspace.state");
  const reply = await page.request.post(`http://127.0.0.1:${port}/mcp`, {
    headers: { Authorization: `Bearer ${view.settings.token}` },
    data: {
      jsonrpc: "2.0",
      id: 1,
      method: "tools/call",
      params: { name: "add_gate", arguments: { sample: sample?.id, name: "Agent gate", gate: rectangle } },
    },
  });
  expect(reply.status()).toBe(200);
  const result = (await reply.json()) as { result: { isError: boolean } };
  expect(result.result.isError).toBe(false);
  await expect(panel.locator(".assistant-step", { hasText: "Drew a gate" })).toHaveCount(2);
  const after = await engine<{ revision: number; undo: string }>(page, "workspace.state");
  expect(after.revision).toBeGreaterThan(before.revision);
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", `Undo: ${after.undo} (Ctrl+Z)`);

  await engine(page, "assistant.set", { server_enabled: false });
});
