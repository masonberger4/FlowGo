import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { defineConfig } from "@playwright/test";

// The browser tests drive the built interface against the real engine,
// through the test host (crates/flowgo-app/examples/devhost.rs). Build the
// interface first: `npm run build`.

// One scratch folder per run, shared with the test files through the
// environment (worker processes inherit it).
process.env.FLOWGO_E2E_DIR ??= mkdtempSync(join(tmpdir(), "flowgo-e2e-"));
const scratch = process.env.FLOWGO_E2E_DIR;
const port = 4318;

export default defineConfig({
  testDir: "e2e",
  // The tests share one engine and build on each other's steps.
  workers: 1,
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  use: {
    baseURL: `http://127.0.0.1:${port}`,
    // FlowGo must draw on a machine without a usable graphics card.
    launchOptions: { args: ["--disable-gpu"] },
    screenshot: "only-on-failure",
  },
  webServer: {
    command: `cargo run --quiet -p flowgo-app --example devhost -- --ui app/dist --data "${join(scratch, "app")}" --port ${port}`,
    cwd: "..",
    url: `http://127.0.0.1:${port}`,
    reuseExistingServer: false,
    timeout: 600_000,
  },
});
