// Screenshots of the main views in both themes (for visual review). Opt-in:
//   SCREENS_DIR=/some/dir pnpm e2e screens
import { expect, test } from "@playwright/test";

const DIR = process.env.SCREENS_DIR;

test.describe("screens", () => {
  test.skip(!DIR, "set SCREENS_DIR to capture screenshots");

  for (const theme of ["dark", "light"] as const) {
    test(`main views (${theme})`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme });
      await page.goto("/?fresh&botdelay=50");
      await expect(page.getByTestId("shell")).toBeVisible();
      await page.waitForTimeout(300);
      await page.screenshot({ path: `${DIR}/${theme}-general.png` });

      await page.getByTestId("thread-link").first().click();
      await expect(page.getByTestId("thread-panel")).toBeVisible();
      await page.waitForTimeout(200);
      await page.screenshot({ path: `${DIR}/${theme}-thread.png` });
      await page.keyboard.press("Escape");

      await page.getByTestId("net-corvidae").hover();
      await page.keyboard.press("Meta+i");
      await expect(page.getByTestId("invite-dialog")).toBeVisible();
      await page.waitForTimeout(200);
      await page.screenshot({ path: `${DIR}/${theme}-invite.png` });
      await page.keyboard.press("Escape");

      await page.keyboard.press("Meta+k");
      await page.getByTestId("switcher-input").fill("wat");
      await page.waitForTimeout(150);
      await page.screenshot({ path: `${DIR}/${theme}-switcher.png` });
      await page.keyboard.press("Escape");

      await page.goto("/?fresh&empty");
      await expect(page.getByTestId("first-run")).toBeVisible();
      await page.waitForTimeout(200);
      await page.screenshot({ path: `${DIR}/${theme}-first-run.png` });

      await page.goto("/?fresh&locked");
      await expect(page.getByTestId("startup-error")).toBeVisible();
      await page.screenshot({ path: `${DIR}/${theme}-locked.png` });
    });
  }

  for (const theme of ["dark", "light"] as const) {
    test(`offline states (${theme})`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme });
      await page.goto("/?fresh&botdelay=50&offline");
      await expect(page.getByTestId("offline-banner")).toBeVisible();
      for (const t of ["on the train, no signal", "will this go through?"]) {
        await page.getByTestId("composer").fill(t);
        await page.getByTestId("composer").press("Enter");
      }
      await page.evaluate(async () => {
        const m = (globalThis as unknown as { __rainshadowMock: { outbox: () => Promise<Array<{ id: string }>>; failPending: (id: string, r: string) => void } }).__rainshadowMock;
        const q = await m.outbox();
        m.failPending(q[1]!.id, "server rejected it (payload too large)");
      });
      await page.waitForTimeout(300);
      await page.screenshot({ path: `${DIR}/${theme}-offline-queued.png` });

      await page.getByTestId("composer").fill("/join #brand-new");
      await page.getByTestId("composer").press("Enter");
      await expect(page.getByTestId("composer-error")).toBeVisible();
      await page.screenshot({ path: `${DIR}/${theme}-offline-action.png` });

      await page.getByTestId("dev-toggle-offline").click();
      await expect(page.getByTestId("offline-banner")).toBeHidden();
      await page.waitForTimeout(150);
      await page.screenshot({ path: `${DIR}/${theme}-back-online.png` });
    });
  }
});
