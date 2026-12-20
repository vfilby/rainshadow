// GUI-only settings (GUI.md §4.9) live in the backend (get_settings / set_settings, app
// config dir). This module just applies them to the document.

import type { MessageFont, SettingsDto } from "../api";

/** Message size in px, the backend's `FONT_SIZE` (settings.rs). Letter layout reads 1.5 px larger. */
export const FONT_SIZE = { min: 10, max: 24, def: 13 } as const;

/** Text size in percent (webview zoom), the backend's `UI_SCALE` and `UI_SCALE_STEP`. */
export const UI_SCALE = { min: 80, max: 200, step: 10, def: 100 } as const;

/** The message faces, in the order the Settings segment shows them. */
export const MESSAGE_FONTS: Array<[MessageFont, string]> = [
  ["system", "System"],
  ["serif", "Serif"],
  ["monospace", "Monospace"],
  ["custom", "Custom"],
];

/**
 * Text size after Zoom In (`dir` 1), Zoom Out (-1) or Actual Size (0) from `cur` percent:
 * the next multiple of the step, within range. 95 zooms in to 100 and out to 90.
 */
export function zoomStep(cur: number, dir: 1 | -1 | 0): number {
  if (dir === 0) return UI_SCALE.def;
  const { min, max, step } = UI_SCALE;
  const n = Number.isFinite(cur) ? cur : UI_SCALE.def;
  const next = dir > 0 ? Math.floor(n / step + 1e-9) * step + step : Math.ceil(n / step - 1e-9) * step - step;
  return Math.min(max, Math.max(min, next));
}

/**
 * A custom font family name as a CSS font-family value: the backend's `clean_font_name`
 * already keeps it to letters, digits, spaces, `-`, `_` and `.`; this quotes it (names with
 * spaces or digits need quotes) and drops anything the backend wouldn't have kept, so a
 * value from the mock or an old file can't break out of the declaration.
 */
export function customFontValue(name: string): string | null {
  const clean = name.replace(/[^\p{L}\p{N} _.-]/gu, "").replace(/\s+/g, " ").trim().slice(0, 64);
  return clean ? `"${clean}"` : null;
}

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

/**
 * Theme (`data-theme` absent = follow macOS), message font and size, text size.
 * `data-font` picks `--font-msg` (app.css); a custom face goes in `--font-custom`, which
 * falls back to the system font when the name isn't installed or is empty. Text size is
 * webview zoom the native side sets (bridge.rs `apply_ui_scale`); in a browser (the mock)
 * CSS `zoom` on the root stands in so the setting can be seen and tested.
 */
export function applySettings(s: SettingsDto, root?: HTMLElement): void {
  if (!root) {
    if (typeof document === "undefined") return; // unit tests
    root = document.documentElement;
  }
  if (s.theme === "system") delete root.dataset.theme;
  else root.dataset.theme = s.theme;
  root.dataset.font = s.message_font;
  const custom = s.message_font === "custom" ? customFontValue(s.custom_font) : null;
  if (custom) root.style.setProperty("--font-custom", custom);
  else root.style.removeProperty("--font-custom");
  root.style.setProperty("--msg-size", `${s.font_size}px`);
  if (!root.classList.contains("tauri")) {
    if (s.ui_scale === UI_SCALE.def) root.style.removeProperty("zoom");
    else root.style.setProperty("zoom", String(s.ui_scale / 100));
  }
  // Nick column in characters, like the TUI's nick_width (longer nicks are truncated).
  // Set by dragging the grip after the nick column in a Log-layout pane (MessageList).
  root.style.setProperty("--nick-col", `${s.nick_width}ch`);
  // Sidebar and thread column widths (px), set by dragging the dividers (Splitter.svelte).
  root.style.setProperty("--sidebar-w", `${s.sidebar_width}px`);
  root.style.setProperty("--thread-w", `${s.thread_width}px`);
}
