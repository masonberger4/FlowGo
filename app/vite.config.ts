import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// The interface is built once and used twice: packed into the Tauri shell,
// and served by the test host (crates/flowgo-app/examples/devhost.rs).
export default defineConfig({
  plugins: [react()],
  // Relative asset paths, so the build works from any root.
  base: "./",
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    // `npm run dev` in a browser talks to a test host started beside it.
    proxy: { "/api": "http://127.0.0.1:4317" },
  },
  build: {
    target: "es2022",
    sourcemap: true,
  },
  test: {
    include: ["tests/**/*.test.ts"],
    environment: "node",
  },
});
