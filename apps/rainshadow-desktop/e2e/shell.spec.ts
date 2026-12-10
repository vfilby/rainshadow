// The shell (REDESIGN §2, §5, §8): sidebar, Catch-up, For you, title bar, Who can read, nick
// card, keymap, palette, keys sheet, offline weather, echo toasts, narrow windows.
import { expect, test, type Page } from "@playwright/test";

const APP = "/?fresh&botdelay=50";

async function open(page: Page, url = APP) {
  await page.goto(url);
  await expect(page.getByTestId("shell")).toBeVisible();
}

test("sidebar: Catch-up row, For you with reasons, numbered buffers, network bands", async ({ page }) => {
  await open(page);
  await expect(page.getByTestId("catchup-row")).toContainText("Catch-up");
  const fy = page.getByTestId("for-you");
  await expect(fy).toContainText("for you");
  await expect(fy.getByTestId("for-you-row").filter({ hasText: "blackberry" })).toContainText("direct");
  await expect(fy).toContainText("in a thread you follow");
  // numbers follow the sidebar order, across the channels / direct messages headings
  await expect(page.getByTestId("buf-#general")).toContainText("1");
  await expect(page.getByTestId("buf-blackberry")).toContainText("4");
  await expect(page.getByTestId("sub-direct-jpod")).toBeVisible();
  // secret channels show a lock in place of `#`, then their tag
  await expect(page.getByTestId("buf-#offshore~n7edv4")).toContainText("~n7edv4");
  await expect(page.getByTestId("buf-#offshore~n7edv4").locator('.hash [data-icon="lock"]')).toBeVisible();
  // bands say who you are there
  await expect(page.getByTestId("net-jpod")).toContainText("as tahlequah");
  // counts only for what's for you; ordinary unread is a dot
  await expect(page.getByTestId("buf-blackberry").locator(".count")).toHaveText("1");
  await expect(page.getByTestId("buf-#shallows").locator(".dot")).toHaveCount(1);
  await expect(page.getByTestId("horizon")).toContainText("clear · 2 networks");
});

test("Catch-up on launch when something is for you; Done here; j/k/↩", async ({ page }) => {
  await open(page, `${APP}&catchup`);
  const cu = page.getByTestId("catchup");
  await expect(cu).toBeVisible();
  await expect(page.getByTestId("buffer-title")).toHaveText("Catch-up");
  await expect(page.getByTestId("catchup-col-jpod")).toContainText("direct message");
  await expect(page.getByTestId("catchup-col-lpod")).toContainText("#watch");
  await expect(cu).toContainText("Reading here marks lines read on this Mac only. Nobody is told.");
  // Done here clears one network
  await page.getByTestId("catchup-col-lpod").getByTestId("done-here").click();
  await expect(page.getByTestId("catchup-col-lpod")).toHaveCount(0);
  // ↩ opens the selected card's buffer (first card: newest for-you item)
  await cu.focus();
  await page.keyboard.press("j");
  await page.keyboard.press("k");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("catchup")).toHaveCount(0);
  // ⌘0 comes back
  await page.keyboard.press("ControlOrMeta+0");
  await expect(page.getByTestId("catchup")).toBeVisible();
});

test("inline reply from a Catch-up card", async ({ page }) => {
  await open(page, `${APP}&catchup`);
  const card = page.getByTestId("catchup-card").filter({ hasText: "direct message" });
  await card.click();
  await card.getByTestId("catchup-reply").fill("on my way");
  await card.getByTestId("catchup-reply").press("Enter");
  await expect(page.getByTestId("catchup-card").filter({ hasText: "direct message" })).toHaveCount(0);
  await page.getByTestId("buf-blackberry").click();
  await expect(page.getByTestId("messages")).toContainText("on my way");
});

test("keymap: ⌘1–9 numbers, ⌥A next for you, ⌥⇥ previous, ⌘[ back", async ({ page }) => {
  await open(page);
  await expect(page.getByTestId("buffer-title")).toHaveText("#general");
  await page.keyboard.press("ControlOrMeta+3");
  await expect(page.getByTestId("buffer-title")).toHaveText("#shallows");
  await page.keyboard.press("Alt+Tab");
  await expect(page.getByTestId("buffer-title")).toHaveText("#general");
  await page.keyboard.press("ControlOrMeta+[");
  await expect(page.getByTestId("buffer-title")).toHaveText("#shallows");
  await page.keyboard.press("ControlOrMeta+]");
  await expect(page.getByTestId("buffer-title")).toHaveText("#general");
  // ⌥A (code KeyA) jumps to something for you; it types while the composer has text
  await page.getByTestId("composer").fill("abc");
  await page.getByTestId("composer").press("Alt+KeyA");
  await expect(page.getByTestId("buffer-title")).toHaveText("#general");
  await page.getByTestId("composer").fill("");
  await page.locator("body").press("Alt+KeyA");
  await expect(page.getByTestId("buffer-title")).not.toHaveText("#general");
});

test("title bar: breadcrumb, kind pill, roster → nick card; who can read lives on Details", async ({ page }) => {
  await open(page);
  await expect(page.getByTestId("kind-pill")).toHaveText(/open\s+·\s5 can read/);
  await page.getByTestId("roster-granny").click();
  const card = page.getByTestId("nick-card");
  await expect(card).toContainText("no presence");
  await expect(card).toContainText("fingerprint");
  await card.getByTestId("nick-card-compare").click();
  await card.getByTestId("nick-card-mark").click();
  await expect(page.getByTestId("toast-command")).toContainText("/verify granny");
  // one place for who can read: the Details sheet. No side panel, no separate ⓘ button.
  await expect(page.getByTestId("open-details")).toHaveCount(0);
  await expect(page.getByTestId("right-column")).toHaveCount(0);
  // ⌘⇧L opens it on Members, with the member actions
  await page.keyboard.press("ControlOrMeta+Shift+L");
  const sheet = page.getByTestId("details-dialog");
  await expect(sheet.getByTestId("nicklist").getByTestId("nick-granny")).toContainText("compared");
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  // the kind pill opens it on Who sees what
  await page.getByTestId("buf-#offshore~n7edv4").click();
  await expect(page.getByTestId("kind-pill")).toContainText("secret");
  await page.getByTestId("kind-pill").click();
  await expect(sheet.getByTestId("details-who")).toBeVisible();
});

test("⋯ menu: notify level with an echo toast; Letter / Log for this buffer", async ({ page }) => {
  await open(page);
  await page.getByTestId("buf-#shallows").click();
  await page.getByTestId("more-menu").click();
  await page.getByTestId("notify-quiet").click();
  await expect(page.getByTestId("toast-command")).toContainText("/notify quiet");
  await expect(page.getByTestId("buf-#shallows")).toContainText("quiet");
  await page.getByTestId("more-menu").click();
  await expect(page.getByTestId("notify-quiet")).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("density-log").click();
  await page.getByTestId("more-menu").click();
  await expect(page.getByTestId("density-log")).toHaveAttribute("aria-checked", "true");
});

test("palette: details pane, digits jump, search entry; keys sheet ⌘/", async ({ page }) => {
  await open(page);
  await page.keyboard.press("ControlOrMeta+k");
  const input = page.getByTestId("switcher-input");
  await input.fill("/inv");
  await expect(page.getByTestId("palette-detail")).toContainText("/invite");
  await input.fill("5");
  await expect(page.getByTestId("palette-item").first()).toContainText("#watch");
  await input.press("Enter");
  await expect(page.getByTestId("buffer-title")).toHaveText("#watch");
  await page.keyboard.press("ControlOrMeta+k");
  await page.getByTestId("switcher-input").fill("stale");
  await expect(page.getByTestId("palette-item").last()).toContainText("Search messages for “stale”");
  await page.keyboard.press("Escape");
  await page.keyboard.press("ControlOrMeta+/");
  await expect(page.getByTestId("keys-sheet")).toContainText("next thing for you");
  await expect(page.getByTestId("key-next_for_you")).toContainText("⌥A");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("keys-sheet")).toHaveCount(0);
});

test("F6 moves between sidebar, messages and composer", async ({ page }) => {
  await open(page);
  await page.getByTestId("composer").focus();
  await page.keyboard.press("F6");
  await expect(page.locator("[data-region=sidebar]")).toContainText(await page.evaluate(() => (document.activeElement?.textContent ?? "").trim().slice(0, 4)));
  await page.keyboard.press("F6");
  expect(await page.evaluate(() => !!document.activeElement?.closest("[data-testid=messages]"))).toBe(true);
  await page.keyboard.press("F6");
  await expect(page.getByTestId("composer")).toBeFocused();
});

test("offline: no banner for a short outage, the horizon rains; banner after two minutes", async ({ page }) => {
  await page.clock.install();
  await open(page);
  await page.evaluate(() => (globalThis as unknown as { __rainshadowMock: { setReachable(r: boolean): void } }).__rainshadowMock.setReachable(false));
  await expect(page.getByTestId("horizon")).toContainText("rain over jpod");
  await expect(page.getByTestId("offline-banner")).toHaveCount(0);
  await expect(page.getByTestId("announcer")).toContainText("out of reach");
  await page.clock.fastForward(125_000);
  await expect(page.getByTestId("offline-banner")).toContainText("out of reach");
  // the countdown isn't in a live region
  await expect(page.getByTestId("offline-banner")).not.toHaveAttribute("aria-live", /.+/);
  await page.evaluate(() => (globalThis as unknown as { __rainshadowMock: { setReachable(r: boolean): void } }).__rainshadowMock.setReachable(true));
  await expect(page.getByTestId("offline-banner")).toHaveCount(0);
  await expect(page.getByTestId("announcer")).toContainText("is back");
});

test("narrow windows: right column gives way, the sidebar becomes an overlay", async ({ page }) => {
  await page.setViewportSize({ width: 680, height: 760 });
  await open(page);
  await expect(page.locator("nav.sidebar")).toBeHidden();
  await page.getByRole("button", { name: "Show the sidebar" }).click();
  await expect(page.locator("nav.sidebar")).toBeVisible();
  await page.getByTestId("buf-#shallows").click();
  await expect(page.getByTestId("buffer-title")).toHaveText("#shallows");
  await expect(page.locator("nav.sidebar")).toBeHidden();
  await expect(page.getByTestId("right-column")).toHaveCount(0);
});
