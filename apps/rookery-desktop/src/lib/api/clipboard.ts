// Clipboard: the Tauri plugin in the app (works over SSH too: the app is local), the web
// API in a browser.

import type { Backend } from "./backend";

/** Seconds an invite link stays on the clipboard (the app clears it natively). */
export const SECRET_CLEAR_SECS = 120;

/**
 * Copy a secret (an invite link). In the app it goes through `copy_secret`: marked
 * concealed for clipboard managers and cleared after two minutes if still there. In a
 * browser (mock) it is a plain copy.
 */
export async function copySecret(b: Backend, text: string): Promise<boolean> {
  if (b.kind !== "tauri") return copyText(b, text);
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("copy_secret", { text });
    return true;
  } catch {
    return copyText(b, text);
  }
}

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
