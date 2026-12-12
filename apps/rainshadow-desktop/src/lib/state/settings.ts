// GUI-only settings (GUI.md §4.9) live in the backend (get_settings / set_settings, app
// config dir). This module just applies them to the document.

import type { SettingsDto } from "../api";

/** Nick column bounds in characters, the backend's `NICK_WIDTH` (settings.rs). */
export const NICK_WIDTH_MIN = 6;
export const NICK_WIDTH_MAX = 24;
/** The backend's default `nick_width`; double-clicking the grip goes back to it. */
export const NICK_WIDTH_DEFAULT = 10;

export function clampNickWidth(n: number): number {
  return Math.min(NICK_WIDTH_MAX, Math.max(NICK_WIDTH_MIN, Math.round(n)));
}

/**
 * The nick column after dragging its grip `dx` px from a column `start` characters wide,
 * with one character `chPx` px wide: whole characters, in range.
 */
export function nickWidthAfterDrag(start: number, dx: number, chPx: number): number {
  if (!(chPx > 0)) return clampNickWidth(start);
  return clampNickWidth(start + dx / chPx);
}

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
  // Set by dragging the grip after the nick column in a Log-layout pane (MessageList).
  root.style.setProperty("--nick-col", `${s.nick_width}ch`);
}
