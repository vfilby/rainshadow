// Offline handling (user item c) against MockBackend: banner, queued sends, failed sends.
import { expect, test, type Page } from "@playwright/test";

const APP = "/?fresh&botdelay=60";

type Mock = {
  setReachable: (r: boolean) => void;
  failPending: (id: string, reason: string) => void;
  outbox: () => Promise<Array<{ id: string }>>;
};

async function mock<T>(page: Page, fn: (m: Mock) => T | Promise<T>): Promise<T> {
  return page.evaluate(`(${fn.toString()})(globalThis.__rainshadowMock)`) as Promise<T>;
}

const composer = (page: Page) => page.getByTestId("composer");
const lines = (page: Page) => page.getByTestId("messages").getByTestId("line");

async function send(page: Page, text: string) {
  await composer(page).fill(text);
  await composer(page).press("Enter");
}

test.describe("offline", () => {
  test("banner shows while the server is down and slides away when it's back @webkit", async ({ page }) => {
    await page.goto(`${APP}&offline`);
    await expect(page.getByTestId("shell")).toBeVisible();
    const banner = page.getByTestId("offline-banner");
    await expect(banner).toBeVisible();
    // `?offline`: out of reach since before launch, so the weather banner shows at once
    await expect(banner).toContainText("out of reach");
    await expect(banner).toContainText("127.0.0.1:7878");
    await expect(page.getByTestId("offline-retry-in")).toContainText(/trying again in \d+ s/);
    // the dev control (mock only) brings the server back
    await page.getByTestId("dev-toggle-offline").click();
    await expect(banner).toBeHidden();
    await expect(page.getByTestId("toast").filter({ hasText: "Back online" })).toBeVisible();
  });

  test("sends while offline are queued, shown pending, and delivered on reconnect", async ({ page }) => {
    await page.goto(`${APP}&offline`);
    await expect(page.getByTestId("offline-banner")).toBeVisible();
    await send(page, "written on the train");
    const mine = lines(page).filter({ hasText: "written on the train" });
    await expect(mine).toHaveAttribute("data-state", "pending");
    await expect(mine.getByTestId("line-pending")).toBeVisible();
    await expect(page.getByTestId("offline-queued")).toHaveText("1 message waiting to go out");
    // no raw transport error anywhere
    await expect(page.getByText(/transport: network error/)).toHaveCount(0);

    await mock(page, (m) => m.setReachable(true));
    await expect(mine).toHaveAttribute("data-state", "sent");
    await expect(page.getByTestId("offline-banner")).toBeHidden();
  });

  test("retry now: still offline keeps the queue; when it works the queue flushes", async ({ page }) => {
    await page.goto(`${APP}&offline`);
    await send(page, "one");
    await send(page, "two");
    await expect(page.getByTestId("offline-queued")).toHaveText("2 messages waiting to go out");
    await page.getByTestId("offline-retry").click();
    await expect(page.getByTestId("offline-banner")).toBeVisible();
    await page.getByTestId("dev-offline").getByRole("checkbox").check();
    await page.getByTestId("offline-retry").click();
    await expect(page.getByTestId("offline-banner")).toBeHidden();
    await expect(lines(page).filter({ hasText: /^.*\btwo\b/ }).last()).toHaveAttribute("data-state", "sent");
  });

  test("a failed send can be retried or discarded; a queued one discarded", async ({ page }) => {
    await page.goto(`${APP}&offline`);
    await send(page, "doomed one");
    await send(page, "doomed two");
    await send(page, "never mind");
    const ids = await mock(page, async (m) => (await m.outbox()).map((p) => p.id));
    await mock(page, new Function("m", `m.failPending("${ids[0]}", "server rejected it"); m.failPending("${ids[1]}", "server rejected it");`) as (m: Mock) => void);

    const one = lines(page).filter({ hasText: "doomed one" });
    await expect(one).toHaveAttribute("data-state", "failed");
    await expect(one.getByTestId("line-failed")).toContainText("Not sent: server rejected it");

    // Retry puts the same message back in the queue (pending again while offline)
    await one.getByTestId("line-retry").click();
    await expect(lines(page).filter({ hasText: "doomed one" })).toHaveCount(1);
    await expect(lines(page).filter({ hasText: "doomed one" })).toHaveAttribute("data-state", "pending");

    // Discard drops the failed line from view
    const two = lines(page).filter({ hasText: "doomed two" });
    await two.getByTestId("line-dismiss").click();
    await expect(lines(page).filter({ hasText: "doomed two" })).toHaveCount(0);

    // A pending one can be discarded from its hover actions: gone for good
    const nm = lines(page).filter({ hasText: "never mind" });
    await nm.hover();
    await nm.getByTestId("act-discard").click();
    await expect(lines(page).filter({ hasText: "never mind" })).toHaveCount(0);
  });

  test("server-bound actions say you're offline instead of a transport error", async ({ page }) => {
    await page.goto(`${APP}&offline`);
    await send(page, "/join #brand-new");
    await expect(page.getByTestId("composer-error")).toContainText("is offline; /join needs the server");
    await expect(page.getByTestId("composer-error")).not.toContainText("transport:");
  });
});
