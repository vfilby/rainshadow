// GUI-only settings (GUI.md §4.9) live in the backend (get_settings / set_settings, app
// config dir). This module just applies them to the document.

import type { SettingsDto } from "../api";

/** Theme (`data-theme` absent = follow macOS), message font and size. */
export function applySettings(s: SettingsDto, root?: HTMLElement): void {
  if (!root) {
    if (typeof document === "undefined") return; // unit tests
    root = document.documentElement;
  }
  if (s.theme === "system") delete root.dataset.theme;
  else root.dataset.theme = s.theme;
  root.dataset.font = s.monospace ? "monospace" : "proportional";
  root.style.setProperty("--msg-size", `${s.font_size}px`);
  // Nick column in characters, like the TUI's nick_width (longer nicks are truncated).
  root.style.setProperty("--nick-col", `${s.nick_width}ch`);
}
