// The platform module: Mac glyphs stay as written on a Mac; Windows and Linux get Ctrl+Shift+L.

import { afterEach, describe, expect, it } from "vitest";
import { Here, backupExamples, diskEncryption, fileManager, fromUserAgent, here, isMac, keys, mod, notifier, os, osName, setOs } from "./platform";

describe("platform", () => {
  afterEach(() => setOs("macos"));

  it("defaults to macOS outside the app, so every other test sees Mac strings", () => {
    expect(os()).toBe("macos");
    expect(isMac()).toBe(true);
    expect(keys("⌘⇧L")).toBe("⌘⇧L");
    expect(keys("⌥↑")).toBe("⌥↑");
    expect(keys("mod", "shift", "L")).toBe("⌘⇧L");
    expect(keys("⌘[", "⌘]")).toBe("⌘[ ⌘]");
    expect(here()).toBe("this Mac");
    expect(Here()).toBe("This Mac");
    expect(fileManager()).toBe("Finder");
    expect(diskEncryption()).toBe("FileVault");
    expect(notifier()).toBe("macOS");
  });

  it("spells shortcuts with Ctrl, Alt and Shift on Windows", () => {
    setOs("windows");
    expect(isMac()).toBe(false);
    expect(mod()).toBe("Ctrl");
    expect(keys("⌘⇧L")).toBe("Ctrl+Shift+L");
    expect(keys("mod", "shift", "L")).toBe("Ctrl+Shift+L");
    expect(keys("⌘K")).toBe("Ctrl+K");
    expect(keys("⌘,")).toBe("Ctrl+,");
    expect(keys("⌘/")).toBe("Ctrl+/");
    expect(keys("⌘1")).toBe("Ctrl+1");
    expect(keys("⌥A")).toBe("Alt+A");
    expect(keys("⌥↑")).toBe("Alt+↑");
    expect(keys("⌥⇥")).toBe("Alt+Tab");
    expect(keys("⇥")).toBe("Tab");
    expect(keys("F6")).toBe("F6");
    expect(keys("esc")).toBe("esc");
    expect(keys("⌘[", "⌘]")).toBe("Ctrl+[ Ctrl+]");
    expect(osName()).toBe("Windows");
    expect(fileManager()).toBe("Explorer");
    expect(here()).toBe("this computer");
    expect(Here()).toBe("This computer");
    expect(diskEncryption()).toBe("BitLocker");
    expect(backupExamples()).toContain("File History");
    expect(notifier()).toBe("Windows");
  });

  it("gives Linux its own words, not Windows' ones", () => {
    setOs("linux");
    expect(keys("⌘⇧F")).toBe("Ctrl+Shift+F");
    expect(osName()).toBe("Linux");
    expect(fileManager()).toBe("Files");
    expect(diskEncryption()).toBeNull();
    expect(here()).toBe("this computer");
    // The desktop environment's notification service shows them, not "Linux".
    expect(notifier()).toBe("your desktop");
  });

  // Only with a DOM (vitest runs in node by default; `applyPlatformClass` is a no-op without one).
  it.skipIf(typeof document === "undefined")("marks <html> with the platform class", () => {
    setOs("windows");
    expect(document.documentElement.classList.contains("windows")).toBe(true);
    expect(document.documentElement.classList.contains("mac")).toBe(false);
    setOs("macos");
    expect(document.documentElement.classList.contains("mac")).toBe(true);
    expect(document.documentElement.classList.contains("windows")).toBe(false);
  });

  it("reads the webview's user agent as a first guess", () => {
    expect(fromUserAgent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/120.0")).toBe("windows");
    expect(fromUserAgent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15")).toBe("macos");
    expect(fromUserAgent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15")).toBe("linux");
  });
});
