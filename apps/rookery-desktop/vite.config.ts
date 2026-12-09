/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { fileURLToPath } from "node:url";

// Tauri expects a fixed dev port and must not have the screen cleared under it.
// `pnpm dev` alone runs the UI in a plain browser against MockBackend.
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  resolve: {
    alias: {
      // Repo-level assets (the raven icon lives in /assets).
      $assets: fileURLToPath(new URL("../../assets", import.meta.url)),
    },
  },
  server: {
    port: 1420,
    strictPort: true,
    fs: { allow: ["../.."] },
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: "safari16",
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
  test: {
    include: ["src/**/*.test.ts"],
  },
});
