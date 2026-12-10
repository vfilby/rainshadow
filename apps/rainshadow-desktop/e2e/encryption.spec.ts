// Encryption at rest (SPEC §9.1) against MockBackend: the unlock screen and Settings.
import { expect, test } from "@playwright/test";

const PASS = "correct horse battery"; // MOCK_PASSCODE

test.describe("encryption at rest", () => {
  test("encrypted data dir: unlock screen, wrong passcode, then unlock @webkit", async ({ page }) => {
    await page.goto("/?fresh&encrypted&botdelay=60");
    const screen = page.getByTestId("unlock");
    await expect(screen).toBeVisible();
    await expect(page.getByTestId("shell")).toHaveCount(0);
    const field = page.getByTestId("unlock-passcode");
    await expect(field).toHaveAttribute("type", "password");
    await expect(field).toHaveAttribute("autocomplete", "current-password");
    await expect(field).toBeFocused();
    await expect(page.getByTestId("unlock-touch-id")).toHaveCount(0);
    await field.fill("not the passcode");
    await field.press("Enter");
    await expect(page.getByTestId("unlock-error")).toHaveText("wrong passcode");
    await expect(field).toHaveValue("");
    await field.fill(PASS);
    await page.getByTestId("unlock-submit").click();
    await expect(page.getByTestId("shell")).toBeVisible();
    await expect(page.getByTestId("buffer-title")).toHaveText("#general");
  });

  test("new data dir: setup screen, mismatched then good passcode, encrypted from the start @webkit", async ({ page }) => {
    await page.goto("/?fresh&setup&empty");
    await expect(page.getByTestId("setup")).toBeVisible();
    await expect(page.getByTestId("shell")).toHaveCount(0);
    const field = page.getByTestId("setup-passcode");
    await expect(field).toHaveAttribute("autocomplete", "new-password");
    await expect(field).toBeFocused();
    await expect(page.getByTestId("setup-touch-id")).toHaveCount(0); // not in the mock without ?touchid
    await field.fill("short");
    await page.getByTestId("setup-again").fill("short");
    await page.getByTestId("setup-submit").click();
    await expect(page.getByTestId("setup-error")).toContainText("at least 8");
    await field.fill("a long passcode");
    await page.getByTestId("setup-again").fill("a long passcodE");
    await page.getByTestId("setup-again").press("Enter");
    await expect(page.getByTestId("setup-error")).toHaveText("The passcodes don't match.");
    await page.getByTestId("setup-again").fill("a long passcode");
    await page.getByTestId("setup-submit").click();
    await expect(page.getByTestId("first-run")).toBeVisible();
    await expect(page.getByTestId("setup")).toHaveCount(0);
  });

  test("new data dir: Touch ID toggle where available", async ({ page }) => {
    await page.goto("/?fresh&setup&touchid");
    await page.getByTestId("setup-passcode").fill("a long passcode");
    await page.getByTestId("setup-again").fill("a long passcode");
    await page.getByTestId("setup-touch-id").check();
    await page.getByTestId("setup-submit").click();
    await expect(page.getByTestId("shell")).toBeVisible();
    await page.getByTestId("open-settings").click();
    const s = page.getByTestId("encryption-settings");
    await expect(s.getByTestId("encryption-state")).toContainText("Encrypted.");
    await expect(s.getByTestId("touch-id")).toBeChecked();
  });

  test("new data dir: continue without encryption", async ({ page }) => {
    await page.goto("/?fresh&setup");
    await expect(page.getByTestId("setup")).toContainText("FileVault");
    await page.getByTestId("setup-skip").click();
    await expect(page.getByTestId("shell")).toBeVisible();
    await page.getByTestId("open-settings").click();
    await expect(page.getByTestId("encryption-settings").getByTestId("encryption-state")).toContainText("Not encrypted");
  });

  test("Touch ID unlock when it's set up", async ({ page }) => {
    await page.goto("/?fresh&encrypted&touchid");
    await page.getByTestId("unlock-touch-id").click();
    await expect(page.getByTestId("shell")).toBeVisible();
  });

  test("settings: encrypt, change passcode, Touch ID unavailable, decrypt", async ({ page }) => {
    await page.goto("/?fresh&botdelay=60");
    await expect(page.getByTestId("shell")).toBeVisible();
    await page.getByTestId("open-settings").click();
    const s = page.getByTestId("encryption-settings");
    await expect(s.getByTestId("encryption-state")).toContainText("Not encrypted");

    await s.getByTestId("enable-encryption").click();
    await expect(s.getByTestId("passcode-new")).toHaveAttribute("autocomplete", "new-password");
    await s.getByTestId("passcode-new").fill("short");
    await s.getByTestId("passcode-again").fill("short");
    await expect(s.getByTestId("encryption-submit")).toBeDisabled();
    await s.getByTestId("passcode-new").fill("a long passcode");
    await s.getByTestId("passcode-again").fill("a long passcodE");
    await expect(s.getByTestId("encryption-submit")).toBeDisabled();
    await s.getByTestId("passcode-again").fill("a long passcode");
    await s.getByTestId("encryption-submit").click();
    await expect(s.getByTestId("encryption-state")).toContainText("Encrypted.");

    // Touch ID: not in this (unsigned/mock) build, and the UI says why.
    await expect(s.getByTestId("touch-id")).toBeDisabled();
    await expect(s.getByTestId("touch-id-unavailable")).toContainText("signed");

    await s.getByTestId("change-passcode").click();
    await s.getByTestId("passcode-current").fill("wrong one!");
    await s.getByTestId("passcode-new").fill("another passcode");
    await s.getByTestId("passcode-again").fill("another passcode");
    await s.getByTestId("encryption-submit").click();
    await expect(s.getByTestId("encryption-error")).toHaveText("wrong passcode");
    await s.getByTestId("passcode-current").fill("a long passcode");
    await s.getByTestId("encryption-submit").click();
    await expect(s.getByTestId("encryption-state")).toContainText("Encrypted.");

    await s.getByTestId("disable-encryption").click();
    await s.getByTestId("passcode-current").fill("another passcode");
    await s.getByTestId("encryption-submit").click();
    await expect(s.getByTestId("encryption-state")).toContainText("Not encrypted");
  });

  test("settings: Touch ID can be turned on where available", async ({ page }) => {
    await page.goto("/?fresh&encrypted&touchid");
    await page.getByTestId("unlock-passcode").fill(PASS);
    await page.getByTestId("unlock-passcode").press("Enter");
    await page.getByTestId("open-settings").click();
    const s = page.getByTestId("encryption-settings");
    await expect(s.getByTestId("touch-id")).toBeChecked();
    await s.getByTestId("touch-id").uncheck();
    await expect(s.getByTestId("touch-id")).not.toBeChecked();
    await s.getByTestId("touch-id").check();
    await expect(s.getByTestId("touch-id")).toBeChecked();
  });
});
