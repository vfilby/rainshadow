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

/** The panels with a draggable divider (Splitter.svelte), in px: the backend's ranges. */
export const PANELS = {
  sidebar_width: { min: 180, max: 480, def: 248, cssVar: "--sidebar-w" },
  thread_width: { min: 320, max: 900, def: 468, cssVar: "--thread-w" },
} as const;
export type PanelKey = keyof typeof PANELS;

/** The conversation column never goes under this while a divider is dragged. */
export const CENTER_MIN = 360;

/**
 * A panel's width after dragging its divider `dx` px (rightwards positive) from `start`:
 * whole px within its range and under `room`, how wide it may get before the conversation
 * column would drop below CENTER_MIN (Infinity when unknown). The sidebar grows as its
 * divider moves right (`grows: 1`); the thread column as its divider moves left (`-1`).
 */
export function panelWidthAfterDrag(key: PanelKey, start: number, dx: number, grows: 1 | -1, room = Infinity): number {
  return clampPanelWidth(key, start + grows * dx, room);
}

export function clampPanelWidth(key: PanelKey, w: number, room = Infinity): number {
  const { min, max } = PANELS[key];
  const cap = Math.max(min, Math.min(max, room));
  return Math.min(cap, Math.max(min, Math.round(w)));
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
  // Sidebar and thread column widths (px), set by dragging the dividers (Splitter.svelte).
  root.style.setProperty("--sidebar-w", `${s.sidebar_width}px`);
  root.style.setProperty("--thread-w", `${s.thread_width}px`);
}
