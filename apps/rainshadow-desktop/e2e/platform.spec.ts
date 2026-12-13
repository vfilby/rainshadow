// Platform wording (lib/platform.ts): the mock is a Mac unless `?os=` says otherwise, so the
// other specs assert Mac glyphs; here the same screens on Windows say Ctrl, Explorer and
// "this computer", and the title-bar inset for the traffic lights is gone.
import { expect, test, type Page } from "@playwright/test";

async function open(page: Page, url: string) {
  await page.goto(url);
  await expect(page.getByTestId("shell")).toBeVisible();
}

test("windows: Ctrl shortcuts, Explorer, this computer, no traffic-light inset", async ({ page }) => {
  await open(page, "/?fresh&botdelay=50&os=windows");
  await expect(page.locator("html")).toHaveClass(/windows/);
  await expect(page.locator("html")).not.toHaveClass(/mac/);
  await expect(page.getByTestId("open-switcher")).toContainText("Ctrl+K");
  await expect(page.getByTestId("open-switcher")).toHaveAttribute("aria-label", "Jump to or run (Ctrl+K)");
  await expect(page.getByTestId("catchup-row")).toContainText("Ctrl+0");
  await expect(page.getByTestId("for-you")).toContainText("Alt+A");

  // The keys sheet: the column is named for the OS and spells the shortcuts its way.
  await page.keyboard.press("Control+/");
  const sheet = page.getByTestId("keys-sheet");
  await expect(sheet).toBeVisible();
  await expect(sheet.locator("thead")).toContainText("Windows");
  await expect(sheet.getByTestId("key-who_can_read")).toContainText("Ctrl+Shift+L");
  await expect(sheet.getByTestId("key-previous_buffer")).toContainText("Alt+Tab");
  await expect(sheet.getByTestId("key-search_all")).toContainText("search everything on this computer");
  await expect(sheet).not.toContainText("⌘");
  await page.keyboard.press("Escape");

  // Settings: the file manager and the system by name, no Touch ID.
  await page.keyboard.press("Control+,");
  const settings = page.getByTestId("settings-dialog");
  await expect(settings).toBeVisible();
  await expect(settings.getByTestId("reveal-data-dir")).toHaveText("Show in Explorer");
  await expect(settings).toContainText("shown by Windows");
  await expect(settings).toContainText("Encryption on this computer");
  await expect(settings).not.toContainText("Touch ID");
  await expect(settings).not.toContainText("this Mac");
  await page.keyboard.press("Escape");

  // No overlay title bar off macOS: nothing is pushed down for it.
  const h = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--titlebar-h").trim());
  expect(h).toBe("0px");
});

test("mac stays as it was: glyphs, Finder, this Mac", async ({ page }) => {
  await open(page, "/?fresh&botdelay=50");
  await expect(page.locator("html")).toHaveClass(/mac/);
  await expect(page.getByTestId("open-switcher")).toContainText("⌘K");
  await page.keyboard.press("ControlOrMeta+,");
  const settings = page.getByTestId("settings-dialog");
  await expect(settings.getByTestId("reveal-data-dir")).toHaveText("Show in Finder");
  await expect(settings).toContainText("Encryption on this Mac");
});

test("linux gets its own words", async ({ page }) => {
  await open(page, "/?fresh&botdelay=50&os=linux");
  await expect(page.locator("html")).toHaveClass(/linux/);
  await expect(page.locator("html")).not.toHaveClass(/mac/);
  await expect(page.getByTestId("open-switcher")).toContainText("Ctrl+K");

  await page.keyboard.press("Control+/");
  const sheet = page.getByTestId("keys-sheet");
  await expect(sheet.locator("thead")).toContainText("Linux");
  await expect(sheet.getByTestId("key-who_can_read")).toContainText("Ctrl+Shift+L");
  await expect(sheet).not.toContainText("⌘");
  await page.keyboard.press("Escape");

  await page.keyboard.press("Control+,");
  const settings = page.getByTestId("settings-dialog");
  await expect(settings.getByTestId("reveal-data-dir")).toHaveText("Show in Files");
  // The desktop environment's notification service, not "Linux", shows them.
  await expect(settings).toContainText("shown by your desktop");
  await expect(settings).not.toContainText("Touch ID");
  await page.keyboard.press("Escape");

  // A native GTK title bar: no inset.
  const h = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--titlebar-h").trim());
  expect(h).toBe("0px");
});
