// Which desktop this is (macOS, Windows, Linux) and the strings that depend on it: shortcut
// glyphs (⌘⇧L on a Mac, Ctrl+Shift+L elsewhere), the file manager's name, "this Mac".
//
// The backend's `app_info.os` is the authority (std::env::consts::OS); `setOs` applies it
// when app info arrives. Before that, the first guess is the webview's user agent inside the
// app, and macOS in a plain browser (the mock), whatever the host, so unit tests and
// Playwright see one set of strings. `?os=windows` on the mock URL overrides that for UI work.
//
// Everything is a function, not a constant, so strings are made when rendered, after the
// platform is known. Branch on `os()`, not on "not mac": Linux gets its own words.

export type Os = "macos" | "windows" | "linux" | (string & {});

let current: Os = detect();

function detect(): Os {
  if (typeof location !== "undefined") {
    const forced = new URLSearchParams(location.search).get("os");
    if (forced) return forced;
  }
  if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window && typeof navigator !== "undefined") {
    return fromUserAgent(navigator.userAgent);
  }
  return "macos";
}

/** The platform a webview user agent says it runs on. */
export function fromUserAgent(ua: string): Os {
  if (/Windows/i.test(ua)) return "windows";
  if (/Mac OS X|Macintosh/i.test(ua)) return "macos";
  if (/Linux|X11/i.test(ua)) return "linux";
  return "macos";
}

export function os(): Os {
  return current;
}

/** Set the platform (from `app_info.os`, or a test) and mark `<html>` with it. */
export function setOs(o: Os): void {
  current = o;
  applyPlatformClass();
}

/** `<html class="mac">` / `windows` / `linux`, next to the `tauri` class App.svelte sets. */
export function applyPlatformClass(): void {
  if (typeof document === "undefined") return;
  const cl = document.documentElement.classList;
  cl.remove("mac", "windows", "linux");
  cl.add(current === "macos" ? "mac" : current === "windows" ? "windows" : "linux");
}

export function isMac(): boolean {
  return current === "macos";
}

/** "macOS", "Windows", "Linux" (anything else as the backend named it). */
export function osName(): string {
  switch (current) {
    case "macos":
      return "macOS";
    case "windows":
      return "Windows";
    case "linux":
      return "Linux";
    default:
      return current;
  }
}

/**
 * Who shows notifications: the OS on macOS and Windows; on Linux the desktop environment's
 * notification service, which "Linux" would misname.
 */
export function notifier(): string {
  return current === "linux" ? "your desktop" : osName();
}

/** The platform modifier: ⌘ on a Mac, Ctrl elsewhere. */
export function mod(): string {
  return isMac() ? "⌘" : "Ctrl";
}

export function alt(): string {
  return isMac() ? "⌥" : "Alt";
}

export function shift(): string {
  return isMac() ? "⇧" : "Shift";
}

const GLYPHS: Record<string, string> = { "⌘": "mod", "⌥": "alt", "⇧": "shift", "⌃": "ctrl" };
const NAMES: Record<string, string> = { "⇥": "Tab", "↩": "Enter", "⌫": "Backspace", "⎋": "Esc" };
const ORDER = ["ctrl", "mod", "alt", "shift"];

/**
 * A shortcut in the platform's notation. Each part is either a modifier name (`mod`, `alt`,
 * `shift`, `ctrl`) or a key written the Mac way (`⌘⇧L`, `⌥↑`, `⇥`, `F6`): on a Mac the parts
 * come back as given (`⌘⇧L`), elsewhere as `Ctrl+Shift+L`, `Alt+↑`, `Tab`. Several parts
 * with a key each are separate shortcuts joined with a space (`⌘[ ⌘]`).
 */
export function keys(...parts: string[]): string {
  if (isMac()) {
    const out: string[] = [];
    let prefix = "";
    for (const part of parts) {
      if (ORDER.includes(part)) prefix += macGlyphs(part);
      else {
        out.push(prefix + part);
        prefix = "";
      }
    }
    if (prefix) out.push(prefix);
    return out.join(" ");
  }
  const out: string[] = [];
  let mods: string[] = [];
  const flush = (key: string | null) => {
    const named = ORDER.filter((m) => mods.includes(m)).map(modName);
    if (key !== null) named.push(NAMES[key] ?? key);
    if (named.length) out.push(named.join("+"));
    mods = [];
  };
  for (const part of parts) {
    if (part in GLYPHS || ORDER.includes(part)) {
      mods.push(GLYPHS[part] ?? part);
      continue;
    }
    let key = "";
    for (const ch of part) {
      if (ch in GLYPHS) mods.push(GLYPHS[ch]!);
      else key += ch;
    }
    flush(key.length ? key : null);
  }
  flush(null);
  return out.join(" ");
}

/** A modifier name (`mod`, `shift`) as its Mac glyph. */
function macGlyphs(name: string): string {
  switch (name) {
    case "mod":
      return "⌘";
    case "alt":
      return "⌥";
    case "shift":
      return "⇧";
    default:
      return "⌃";
  }
}

function modName(m: string): string {
  switch (m) {
    case "mod":
    case "ctrl":
      return "Ctrl";
    case "alt":
      return "Alt";
    default:
      return "Shift";
  }
}

/** Where "Show in …" goes: Finder, Explorer, or the desktop's file manager. */
export function fileManager(): string {
  switch (current) {
    case "macos":
      return "Finder";
    case "windows":
      return "Explorer";
    default:
      return "Files";
  }
}

/** "this Mac" / "this computer": the device whose history, keys and settings these are. */
export function here(): string {
  return isMac() ? "this Mac" : "this computer";
}

/** `here()` at the start of a sentence or label. */
export function Here(): string {
  return isMac() ? "This Mac" : "This computer";
}

/** Whole-disk encryption the setup screen can point at; null where there is no one answer. */
export function diskEncryption(): string | null {
  switch (current) {
    case "macos":
      return "FileVault";
    case "windows":
      return "BitLocker";
    default:
      return null;
  }
}

/** Where plaintext copies can linger after encrypting: the platform's backup and snapshot features. */
export function backupsAndSnapshots(): string {
  switch (current) {
    case "macos":
      return "Time Machine backups and APFS snapshots";
    case "windows":
      return "File History backups, OneDrive and restore points";
    default:
      return "backups and filesystem snapshots";
  }
}

/** The short list the privacy sheet names in parentheses. */
export function backupExamples(): string {
  switch (current) {
    case "macos":
      return "Time Machine, local snapshots, sync";
    case "windows":
      return "File History, OneDrive, restore points";
    default:
      return "backups, snapshots, sync";
  }
}
