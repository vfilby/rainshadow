// Picks the backend: TauriBackend inside the app, MockBackend in a plain browser.
// Force the mock in the app with `?mock` (or VITE_ROOKERY_MOCK=1) for UI work.

import type { Backend } from "./backend";
import { MockBackend } from "./mock";
import { TauriBackend } from "./tauri";

export * from "./backend";
export { MockBackend, parseMock } from "./mock";
export { TauriBackend, EVENT_CHANNEL } from "./tauri";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function createBackend(): Backend {
  const params = typeof location !== "undefined" ? new URLSearchParams(location.search) : null;
  const forceMock = params?.has("mock") || import.meta.env.VITE_ROOKERY_MOCK === "1";
  if (isTauri() && !forceMock) return new TauriBackend();
  return new MockBackend({ empty: params?.has("empty") ?? false });
}
