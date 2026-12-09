// Clipboard: the Tauri plugin in the app (works over SSH too: the app is local), the web
// API in a browser.

import type { Backend } from "./backend";

export async function copyText(b: Backend, text: string): Promise<boolean> {
  try {
    if (b.kind === "tauri") {
      const { writeText } = await import("@tauri-apps/plugin-clipboard-manager");
      await writeText(text);
    } else {
      await navigator.clipboard.writeText(text);
    }
    return true;
  } catch {
    return false;
  }
}
