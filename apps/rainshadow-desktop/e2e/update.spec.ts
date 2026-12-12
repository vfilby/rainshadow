// Update notice (src-tauri/src/update.rs) against MockBackend: `?update` pretends GitHub has
// a newer release.
import { expect, test, type Page } from "@playwright/test";

const APP = "/?fresh&botdelay=60";

type Mock = {
  emitApp: (e: unknown) => void;
  updatesOpened: number;
};

async function mock<T>(page: Page, fn: (m: Mock) => T | Promise<T>): Promise<T> {
  return page.evaluate(`(${fn.toString()})(globalThis.__rainshadowMock)`) as Promise<T>;
}

test.describe("updates", () => {
  test("a newer release shows a banner; Download opens it, Later hides it", async ({ page }) => {
    await page.goto(`${APP}&update`);
    const banner = page.getByTestId("update-banner");
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("rainshadow 0.0.2 is available");
    await expect(banner).toContainText("you have 0.0.1");
    await page.getByTestId("update-download").click();
    await expect.poll(() => mock(page, (m) => m.updatesOpened)).toBe(1);
    await page.getByTestId("update-later").click();
    await expect(banner).toBeHidden();
    // Check for Updates… (menu) brings it back
    await mock(page, (m) => m.emitApp({ type: "menu", action: "check_for_updates" }));
    await expect(banner).toBeVisible();
  });

  test("a server behind the newest release gets an info icon and a note in its menu", async ({ page }) => {
    await page.goto(`${APP}&update`);
    await expect(page.getByTestId("shell")).toBeVisible();
    const icon = page.getByTestId("server-update-jpod");
    await expect(icon).toBeVisible();
    await expect(icon).toHaveAttribute("title", /runs rainshadow 0\.0\.1 · 0\.0\.2 is out/);
    await page.getByTestId("net-jpod").hover();
    await page.getByRole("button", { name: "More for jpod" }).click();
    await expect(page.getByTestId("server-line-jpod")).toContainText("rainshadow 0.0.1");
    await expect(page.getByTestId("server-line-jpod")).toContainText("0.0.2 is out");
    await page.keyboard.press("Escape");
    // Opens "What the server sees", which names the version too.
    await icon.click();
    await expect(page.getByTestId("privacy-dialog")).toContainText("rainshadow 0.0.1 (0.0.2 is out");
  });

  test("no icon when the server is current", async ({ page }) => {
    await page.goto(APP);
    await expect(page.getByTestId("shell")).toBeVisible();
    await expect(page.getByTestId("server-update-jpod")).toHaveCount(0);
    await page.getByTestId("net-jpod").hover();
    await page.getByRole("button", { name: "More for jpod" }).click();
    await expect(page.getByTestId("server-line-jpod")).toContainText("rainshadow 0.0.1");
  });

  test("no banner when up to date; checking says so", async ({ page }) => {
    await page.goto(APP);
    await expect(page.getByTestId("shell")).toBeVisible();
    await expect(page.getByTestId("update-banner")).toBeHidden();
    await mock(page, (m) => m.emitApp({ type: "menu", action: "check_for_updates" }));
    await expect(page.getByTestId("toast").filter({ hasText: "rainshadow 0.0.1 is the latest version" })).toBeVisible();
  });

  test("an update_available event shows the banner", async ({ page }) => {
    await page.goto(APP);
    await expect(page.getByTestId("shell")).toBeVisible();
    await mock(page, (m) =>
      m.emitApp({ type: "update_available", update: { current: "0.0.1", latest: "0.0.3", url: "https://github.com/vfilby/rainshadow/releases/tag/v0.0.3" } }),
    );
    await expect(page.getByTestId("update-banner")).toContainText("rainshadow 0.0.3 is available");
  });

  test("Settings has the check-for-updates switch and the version", async ({ page }) => {
    await page.goto(APP);
    await expect(page.getByTestId("shell")).toBeVisible();
    await mock(page, (m) => m.emitApp({ type: "menu", action: "settings" }));
    await expect(page.getByTestId("about-version")).toContainText("version 0.0.1 (mock)");
    const sw = page.getByTestId("set-check-updates");
    await expect(sw).toBeChecked();
    await sw.uncheck();
    await expect(sw).not.toBeChecked();
  });
});
