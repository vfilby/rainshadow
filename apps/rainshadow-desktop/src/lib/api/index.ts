// Picks the backend: TauriBackend inside the app, MockBackend in a plain browser.
// Force the mock in the app with `?mock` (or VITE_RAINSHADOW_MOCK=1) for UI work.
//
// Mock URL parameters (dev and Playwright): `?empty` first run, `?locked` data dir held by
// another client, `?encrypted` encrypted data dir (unlock screen; `?touchid` adds Touch ID),
// `?setup` a new data dir (the encryption setup screen; add `?empty` for a real first run),
// `?catchup` open Catch-up on launch under `?fresh` (the app's default when something is for you),
// `?offline` server unreachable (sends queue; with a dev control to bring
// it back), `?dev` the dev control only, `?botdelay=ms`, `?joindelay=ms`, `?os=windows|linux`
// the platform the UI adapts to (shortcut glyphs, wording; see lib/platform.ts).

import type { Backend } from "./backend";
import { MockBackend } from "./mock";
import { TauriBackend } from "./tauri";

export * from "./backend";
export { copySecret, copyText, SECRET_CLEAR_SECS } from "./clipboard";
export { MockBackend, parseMock, LOCKED_MESSAGE, DEFAULT_SETTINGS, MOCK_PASSCODE } from "./mock";
export { TauriBackend, EVENT_CHANNEL, APP_CHANNEL } from "./tauri";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function createBackend(): Backend {
  const params = typeof location !== "undefined" ? new URLSearchParams(location.search) : null;
  const forceMock = params?.has("mock") || import.meta.env.VITE_RAINSHADOW_MOCK === "1";
  if (isTauri() && !forceMock) return new TauriBackend();
  const num = (k: string) => {
    const v = params?.get(k);
    return v !== null && v !== undefined && v !== "" && Number.isFinite(Number(v)) ? Number(v) : undefined;
  };
  const mock = new MockBackend({
    empty: params?.has("empty") ?? false,
    locked: params?.has("locked") ?? false,
    encrypted: params?.has("encrypted") ?? false,
    touchId: params?.has("touchid") ?? false,
    needsSetup: params?.has("setup") ?? false,
    update: params?.has("update") ?? false,
    offline: params?.has("offline") ?? false,
    botDelayMs: num("botdelay"),
    joinDelayMs: num("joindelay"),
    persistSettings: !params?.has("fresh"),
    catchUp: params?.has("catchup") ?? false,
    os: params?.get("os") ?? undefined,
  });
  // Playwright drives native-only events (menu actions, notification clicks) through this.
  (globalThis as { __rainshadowMock?: MockBackend }).__rainshadowMock = mock;
  return mock;
}
