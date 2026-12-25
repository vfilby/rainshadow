// Getting in and trust flows (REDESIGN §6, §7; audit A1, A6, F1, U2; trust P5–P9), against
// `vite` + MockBackend.
import { expect, test, type Page } from "@playwright/test";

const JOIN = "rainshadow://rain.example.org/join?v=3&tls=1&s=ncf6wYThraNp3Hvw6g3zECqKhSQwhfk-zBzUoVwStal&fp=TmUAlDh1NMWtbQSxQ7rctC";
const JOIN_FP = "4e65 0094 3875 34c5 ad6d 04b1 43ba dcb4";
const DEVICE = `${JOIN.replace("/join?", "/device?")}&m=0ChcG_t-jv-AKfS24Ez_iQ`;
const CREATE = "rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=Tk_9-a";

async function shell(page: Page, q = "") {
  await page.goto(`/?fresh&botdelay=60${q}`);
  await expect(page.getByTestId("shell")).toBeVisible();
}

/** Open #offshore (a secret channel in the mock world). */
async function offshore(page: Page) {
  await page.locator('[data-testid^="buf-#offshore"]').first().click();
  await expect(page.getByTestId("buffer-title")).toContainText("offshore~");
}

const jpod = (page: Page) =>
  page.evaluate(async () => {
    const m = (globalThis as unknown as { __rainshadowMock: { networks(): Promise<Array<{ id: string; name: string }>> } }).__rainshadowMock;
    return (await m.networks()).find((n) => n.name === "jpod")!.id;
  });

test.describe("sheets and focus (audit A1)", () => {
  test("⌘I: the sheet takes focus at once; typing never reaches the composer @webkit", async ({ page }) => {
    await shell(page);
    await page.locator('[data-testid^="buf-#general"]').first().click();
    const composer = page.getByTestId("composer");
    await composer.click();
    await page.keyboard.press("ControlOrMeta+i");
    await page.keyboard.type("oops"); // before anything async could have rendered
    const dlg = page.getByTestId("invite-dialog");
    await expect(dlg).toBeVisible();
    await expect(composer).toHaveValue("");
    await expect(page.getByTestId("invite-note")).toBeFocused();
    // everything behind the sheet is inert
    expect(await page.evaluate(() => !!document.querySelector('[data-testid="shell"]')?.closest("[inert]"))).toBe(true);
    // Tab stays inside the sheet
    for (let i = 0; i < 8; i++) {
      await page.keyboard.press("Tab");
      expect(await dlg.evaluate((el) => el.contains(document.activeElement))).toBe(true);
    }
    // Esc closes and gives focus back
    await page.keyboard.press("Escape");
    await expect(dlg).toBeHidden();
    expect(await page.evaluate(() => !!document.querySelector('[data-testid="shell"]')?.closest("[inert]"))).toBe(false);
    await expect(composer).toBeFocused();
  });

  test("reduced motion: sheets appear without animation", async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await shell(page);
    await page.keyboard.press("ControlOrMeta+,");
    const d = await page
      .getByTestId("settings-dialog")
      .evaluate((el) => parseFloat(getComputedStyle(el).animationDuration) * (getComputedStyle(el).animationDuration.endsWith("ms") ? 1 : 1000));
    expect(d).toBeLessThan(1);
  });
});

test.describe("first run (REDESIGN §7)", () => {
  test("paste → check the fingerprint → waiting room → admitted, all on first run @webkit", async ({ page }) => {
    await page.goto("/?fresh&empty&joindelay=1500");
    await expect(page.getByTestId("first-run")).toBeVisible();
    await expect(page.getByTestId("link-field")).toBeFocused();
    await page.getByTestId("link-field").fill(JOIN);
    await page.getByTestId("link-field").dispatchEvent("paste");
    // the link said what it is: straight to step 2
    await expect(page.getByTestId("join-nick")).toBeFocused();
    await expect(page.getByTestId("join-fp-preview")).toHaveText(new RegExp(JOIN_FP.replace(/ /g, "\\s+")));
    await expect(page.getByTestId("first-run")).toContainText("read it out loud");
    await page.getByTestId("join-nick").fill("blackberry");
    await expect(page.getByTestId("first-run")).toContainText("How you'll appear");
    await page.getByTestId("join-submit").click();
    // F1: first run stays, as a waiting room that names who it waits on
    await expect(page.getByTestId("join-waiting")).toBeVisible();
    await expect(page.getByTestId("first-run")).toBeVisible();
    await expect(page.getByTestId("join-waiting")).toContainText("Inviter's rainshadow admits you");
    await expect(page.getByTestId("join-fp")).toHaveText(JOIN_FP);
    await expect(page.getByTestId("join-waiting")).toContainText(/waiting under a minute/);
    // the inviter admits us: compare with them, then in
    await expect(page.getByTestId("joined")).toBeVisible();
    await expect(page.getByTestId("joined-fp")).toHaveText(new RegExp(JOIN_FP.replace(/ /g, "\\s+")));
    await page.getByTestId("fp-later").click();
    await expect(page.getByTestId("shell")).toBeVisible();
    await expect(page.getByTestId("buffer-title")).toHaveText(/^pod-/);
  });

  test("wait in the background, cancel, and a link that's cut short", async ({ page }) => {
    await page.goto("/?fresh&empty&joindelay=600000");
    await page.getByTestId("link-field").fill(JOIN.slice(0, 60));
    await page.getByTestId("link-next").click();
    await expect(page.getByTestId("link-problem")).toContainText("cut short");
    await expect(page.getByTestId("link-field")).toHaveAttribute("aria-invalid", "true");
    await page.getByTestId("link-field").fill(JOIN);
    await page.getByTestId("link-next").click();
    await page.getByTestId("join-nick").fill("blackberry");
    await page.getByTestId("join-submit").click();
    await expect(page.getByTestId("join-waiting")).toBeVisible();
    await page.getByTestId("cancel-join").click();
    await expect(page.getByTestId("join-nick")).toBeVisible();
    await page.getByTestId("join-submit").click();
    await page.getByTestId("wait-background").click();
    await expect(page.getByTestId("shell")).toBeVisible();
    await expect(page.getByTestId("pending-join")).toBeVisible();
  });

  test("a creation link goes to naming the network; server help is behind a disclosure", async ({ page }) => {
    await page.goto("/?fresh&empty");
    await expect(page.getByTestId("server-explainer")).not.toHaveAttribute("open", "");
    await page.getByTestId("server-explainer").locator("summary").click();
    await expect(page.getByTestId("server-explainer")).toContainText("rainshadow-server --db rainshadow.db ticket");
    await page.getByTestId("link-field").fill(CREATE);
    await page.getByTestId("link-next").click();
    await expect(page.getByTestId("network-name")).toBeFocused();
    await expect(page.getByTestId("create-network-form")).toContainText("127.0.0.1:7878");
    await page.getByTestId("network-name").fill("kpod");
    await page.getByTestId("network-nick").fill("alice");
    await page.getByTestId("create-network-submit").click();
    await expect(page.getByTestId("shell")).toBeVisible();
    await expect(page.getByTestId("buffer-title")).toHaveText("kpod");
  });

  test("a device link asks for no nick: it shows the other device's fingerprint and adds this one", async ({ page }) => {
    await page.goto("/?fresh&empty");
    await page.getByTestId("link-field").fill(DEVICE);
    await page.getByTestId("link-field").dispatchEvent("paste");
    await expect(page.getByTestId("device-submit")).toBeFocused();
    await expect(page.getByTestId("join-nick")).toHaveCount(0);
    await expect(page.getByTestId("device-fp-preview")).toHaveText(JOIN_FP);
    await expect(page.getByTestId("first-run")).toContainText("A device link for rain.example.org");
    await page.getByTestId("device-submit").click();
    // the demo backend can't add devices: the error stays on the step
    await expect(page.getByTestId("device-error")).toContainText("can't add devices");
  });
});

test.describe("device link (SPEC §3.2)", () => {
  test("/device link shows a QR code and a copy button, then says when the device is in @webkit", async ({ page, browserName }) => {
    await shell(page);
    await page.locator('[data-testid^="buf-#general"]').first().click();
    const lines = await page.getByTestId("line").count();
    await page.getByTestId("composer").fill("/device link");
    await page.getByTestId("composer").press("Enter");
    const dlg = page.getByTestId("device-link-dialog");
    await expect(dlg).toBeVisible();
    // the code: a square, black on white whatever the theme, big enough to scan
    const svg = page.getByTestId("device-qr").locator("svg");
    await expect(svg).toBeVisible();
    const box = (await svg.boundingBox())!;
    expect(Math.abs(box.width - box.height)).toBeLessThan(1);
    expect(box.width).toBeGreaterThan(200);
    expect((await svg.locator("path").getAttribute("d"))!.length).toBeGreaterThan(500);
    await expect(svg.locator("rect")).toHaveAttribute("fill", "#fff");
    await expect(page.getByTestId("device-link-fp")).toHaveText(/^\s*([0-9a-f]{4}\s+){7}[0-9a-f]{4}\s*$/);
    await expect(page.getByTestId("device-link-warning")).toContainText("type the code their device shows");
    // the link is a secret: on the clipboard only when asked, never in the buffer
    const link = await page.getByTestId("device-link").inputValue();
    expect(link).toMatch(/^rainshadow:\/\/127\.0\.0\.1:7878\/device\?/);
    if (browserName === "chromium") {
      expect(await page.evaluate(() => navigator.clipboard.readText())).not.toBe(link);
      await page.getByTestId("copy-device-link").click();
      await expect(page.getByTestId("copy-device-link")).toHaveText(/Copied/);
      expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(link);
    }
    // this device has a (made-up) name from the start, and it can be changed here
    const rows = page.getByTestId("device-row");
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toContainText("dusky-orca");
    await page.getByTestId("device-rename").click();
    await page.getByTestId("device-name").fill("desk mac");
    await page.getByTestId("device-name").press("Enter");
    await expect(rows.first()).toContainText("desk mac");
    // the new device arrives: the code leaves the screen, the device is listed by name
    type Mock = { __rainshadowMock: { useDeviceLink(name: string): unknown; finishHistory(error?: string | null): void } };
    await page.evaluate(() => (globalThis as unknown as Mock).__rainshadowMock.useDeviceLink("amber-heron"));
    await expect(page.getByTestId("device-arrived")).toContainText("amber-heron is in");
    await expect(page.getByTestId("device-qr")).toHaveCount(0);
    await expect(page.getByTestId("device-link")).toHaveCount(0);
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(1)).toContainText("amber-heron");
    // Its history is still going out from this Mac (issue #1): the sheet says so, Done isn't
    // Done yet, and every way out asks first.
    await expect(page.getByTestId("device-history-sending")).toContainText("Keep rainshadow open");
    await expect(page.getByTestId("device-link-done")).toHaveText("Sending history…");
    await page.keyboard.press("Escape");
    await expect(dlg).toBeVisible();
    await expect(page.getByTestId("device-link-confirm")).toContainText("History is still being sent");
    await page.getByTestId("device-link-keep").click();
    await expect(page.getByTestId("device-link-confirm")).toHaveCount(0);
    // Sent: Done is Done, and Esc closes without asking.
    await page.evaluate(() => (globalThis as unknown as Mock).__rainshadowMock.finishHistory());
    await expect(page.getByTestId("device-history-done")).toContainText("You can close this");
    await expect(page.getByTestId("device-link-done")).toHaveText("Done");
    await page.keyboard.press("Escape");
    await expect(dlg).toBeHidden();
    expect(await page.getByTestId("line").count()).toBe(lines);
  });

  test("/hook add shows the link in a sheet with a copy button; nothing lands in the buffer @webkit", async ({ page }) => {
    await shell(page);
    await page.locator('[data-testid^="buf-#general"]').first().click();
    const lines = await page.getByTestId("line").count();
    await page.getByTestId("composer").fill("/hook add ci");
    await page.getByTestId("composer").press("Enter");
    const dlg = page.getByTestId("hook-link-dialog");
    await expect(dlg).toBeVisible();
    await expect(dlg).toContainText("~ci can post into #general now");
    await expect(page.getByTestId("hook-link")).toHaveValue(/^rainshadow:\/\/.+\/hook\?/);
    await expect(dlg).toContainText("rainshadow-hook send");
    await expect(page.getByTestId("copy-hook-link")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dlg).toBeHidden();
    // the channel is told who added it, but never the link
    const messages = page.getByTestId("messages");
    await expect(messages).toContainText("webhook ~ci added by tahlequah");
    await expect(messages).not.toContainText("rainshadow://");
    expect(await page.getByTestId("line").count()).toBeGreaterThanOrEqual(lines);
    // /hook link opens it again; /hook remove says so in the buffer
    await page.getByTestId("composer").fill("/hook link ci");
    await page.getByTestId("composer").press("Enter");
    await expect(dlg).toBeVisible();
    await expect(dlg).toContainText("The link for ~ci");
    await page.keyboard.press("Escape");
    await page.getByTestId("composer").fill("/hook remove ci");
    await page.getByTestId("composer").press("Enter");
    await expect(messages).toContainText("webhook ~ci removed; its link no longer works");
  });

  test("quitting while the new device's history is still going out asks first @webkit", async ({ page }) => {
    await shell(page);
    await page.locator('[data-testid^="buf-#general"]').first().click();
    await page.getByTestId("composer").fill("/device link");
    await page.getByTestId("composer").press("Enter");
    await expect(page.getByTestId("device-link-dialog")).toBeVisible();
    type Mock = { __rainshadowMock: { useDeviceLink(name: string): unknown; finishHistory(error?: string | null): void } };
    await page.evaluate(() => (globalThis as unknown as Mock).__rainshadowMock.useDeviceLink("amber-heron"));
    await expect(page.getByTestId("device-arrived")).toContainText("amber-heron is in");
    // Close anyway, then /quit: the quit sheet names the device and keeps the app open.
    await page.keyboard.press("Escape");
    await page.getByTestId("device-link-close-anyway").click();
    await expect(page.getByTestId("device-link-dialog")).toBeHidden();
    await page.getByTestId("composer").fill("/quit");
    await page.getByTestId("composer").press("Enter");
    const quit = page.getByTestId("quit-dialog");
    await expect(quit).toContainText("amber-heron");
    await page.getByTestId("quit-keep").click();
    await expect(quit).toBeHidden();
    // Once sent, /quit in the browser only says how to quit.
    await page.evaluate(() => (globalThis as unknown as Mock).__rainshadowMock.finishHistory());
    await page.getByTestId("composer").fill("/quit");
    await page.getByTestId("composer").press("Enter");
    await expect(quit).toHaveCount(0);
  });
});

test.describe("invite (REDESIGN §7)", () => {
  test("three steps: who → send and confirm → admitted, compare, invites list", async ({ page }) => {
    await shell(page);
    const net = await jpod(page);
    await page.keyboard.press("ControlOrMeta+i");
    const dlg = page.getByTestId("invite-dialog");
    // nothing is minted until asked (audit U2)
    await expect(page.getByTestId("invite-link")).toHaveCount(0);
    await expect(dlg).toContainText("Works once");
    await page.keyboard.type("scarlet");
    await expect(dlg).toContainText("/network invite scarlet");
    await page.keyboard.press("Enter");
    await expect(dlg).toContainText("Invite scarlet to jpod");
    const link = await page.getByTestId("invite-link").inputValue();
    expect(link).toMatch(/^rainshadow:\/\/127\.0\.0\.1:7878\/join\?v=3&/);
    await expect(page.getByTestId("invite-fp")).toHaveText(/^\s*([0-9a-f]{4}\s+){7}[0-9a-f]{4}\s*$/);
    await page.getByTestId("copy-invite").click();
    await expect(page.getByTestId("copy-invite")).toHaveText(/Copied/);
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(link);
    // someone uses it: the path moves on to comparing
    await page.evaluate(
      ([n]) => (globalThis as unknown as { __rainshadowMock: { useInvite(n: string, nick: string): unknown } }).__rainshadowMock.useInvite(n!, "scarlet"),
      [net],
    );
    await expect(page.getByTestId("invite-compare")).toBeVisible();
    await expect(page.getByTestId("invite-path")).toContainText('calling itself "scarlet"');
    await page.getByTestId("invite-matches").click();
    await expect(page.getByTestId("toast").last()).toContainText(/marked scarlet as compared/i);
    await page.getByTestId("see-invites").click();
    const row = page.getByTestId("invite-row").filter({ hasText: "scarlet" });
    await expect(row).toContainText("used: someone was admitted");
  });

  test("/network invite <note> lands on the link, not the invites list", async ({ page }) => {
    await shell(page);
    await jpod(page);
    await page.getByTestId("composer").fill("/network invite jeeves");
    await page.getByTestId("composer").press("Enter");
    const dlg = page.getByTestId("invite-dialog");
    await expect(dlg).toContainText("Invite jeeves to jpod");
    await expect(page.getByTestId("invites-list")).toHaveCount(0);
    const link = await page.getByTestId("invite-link").inputValue();
    expect(link).toMatch(/^rainshadow:\/\/127\.0\.0\.1:7878\/join\?v=3&/);
    await page.getByTestId("copy-invite").click();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(link);
    // exactly one invite was made, and it carries the note
    await page.getByTestId("see-invites").click();
    await expect(page.getByTestId("invite-row")).toHaveCount(1);
    await expect(page.getByTestId("invite-row")).toContainText("jeeves");
  });

  test("cancel mints nothing; unused invites can be revoked", async ({ page }) => {
    await shell(page);
    await page.keyboard.press("ControlOrMeta+i");
    await page.getByRole("button", { name: "Cancel" }).click();
    await page.keyboard.press("ControlOrMeta+i");
    await expect(page.getByTestId("see-invites")).toHaveCount(0); // still no invites
    await page.getByTestId("create-invite").click();
    await page.getByTestId("see-invites").click();
    await expect(page.getByTestId("invite-row")).toHaveCount(1);
    await expect(page.getByTestId("invite-row")).toContainText("(no note)");
    await page.getByTestId("invite-row").getByRole("button", { name: /Revoke/ }).click();
    await expect(page.getByTestId("invite-row")).toHaveCount(0);
  });
});

test.describe("trust surfaces (REDESIGN §6)", () => {
  test("Details: who sees what, members with compared marks, tabs by keyboard", async ({ page }) => {
    await shell(page);
    await offshore(page);
    await page.getByTestId("kind-pill").click();
    const dlg = page.getByTestId("details-dialog");
    await expect(dlg).toContainText("Who sees what");
    await expect(page.getByTestId("details-who")).toContainText("Rest of jpod");
    await expect(page.getByTestId("details-who")).toContainText("Usually nothing");
    await expect(dlg).toContainText("Its tag");
    await page.getByTestId("tab-who").focus();
    await page.keyboard.press("ArrowRight");
    await expect(page.getByTestId("tab-members")).toBeFocused();
    await expect(page.getByTestId("details-members")).toBeVisible();
    const blackberry = page.getByTestId("details-members").getByTestId("nick-blackberry");
    await expect(blackberry).toContainText(/not compared/);
    await blackberry.click();
    await page.getByTestId("mark-compared-blackberry").click();
    await expect(blackberry).toContainText(/compared/);
    await expect(blackberry).not.toContainText(/not compared/);
    // the old channel settings live on the Settings tab
    await page.getByTestId("tab-settings").click();
    await expect(page.getByTestId("channel-settings")).toBeVisible();
    await expect(page.getByTestId("channel-settings-note")).toContainText("Secret channels can't be renamed");
  });

  test("Details → Settings saves a listed channel and closes", async ({ page }) => {
    await shell(page);
    await page.locator('[data-testid^="buf-#general"]').first().click();
    await page.getByTestId("kind-pill").click();
    await page.getByTestId("tab-settings").click();
    await page.getByTestId("channel-settings-group").fill("Projects");
    await expect(page.getByTestId("channel-settings")).toContainText("/group Projects");
    await page.getByTestId("channel-settings-save").click();
    await expect(page.getByTestId("details-dialog")).toBeHidden();
  });

  test("What the server sees: never / can see, your last message, This Mac", async ({ page }) => {
    await shell(page);
    await offshore(page);
    await page.getByTestId("kind-pill").click();
    await page.getByTestId("open-privacy").click();
    const dlg = page.getByTestId("privacy-dialog");
    await expect(dlg).toContainText("it never sees");
    await expect(dlg).toContainText("who shares a group with whom");
    await expect(dlg).toContainText("the operator's word, not math");
    await expect(page.getByTestId("server-view")).toContainText("ordinary message, not a membership change");
    await expect(dlg).toContainText("Based on SPEC §13");
    await page.getByTestId("tab-mac").click();
    await expect(page.getByTestId("privacy-mac")).toContainText("Not encrypted at rest");
    await page.getByTestId("tab-network").click();
    await expect(page.getByTestId("privacy-network")).toContainText("invitation");
  });

  test("Add to channel shows the consequences first", async ({ page }) => {
    await shell(page);
    await offshore(page);
    await page.getByTestId("kind-pill").click();
    await page.getByTestId("details-add").click();
    const dlg = page.getByTestId("invite-channel-dialog");
    await expect(dlg).toBeVisible();
    const first = dlg.getByRole("radio").first();
    await expect(first).toBeFocused();
    await page.keyboard.press("ArrowDown");
    await expect(dlg.getByRole("radio").nth(1)).toBeFocused();
    await expect(dlg.getByRole("radio").nth(1)).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("add-preview")).toContainText("won't see");
    await expect(page.getByTestId("add-preview")).toContainText("can read from here on");
    await expect(page.getByTestId("add-preview")).toContainText("usually not that they were added");
  });

  test("⌘⇧F searches everything, grouped by network, and says there's no server search", async ({ page }) => {
    await shell(page);
    await page.keyboard.press("ControlOrMeta+Shift+f");
    const dlg = page.getByTestId("search-dialog");
    await expect(dlg).toContainText("Search everything");
    await page.getByTestId("search-input").fill("the");
    await page.getByTestId("search-input").press("Enter");
    await expect(page.getByTestId("search-group").first()).toBeVisible();
    await expect(dlg).toContainText("There is no server search.");
  });

  test("Settings: layout, what opens on launch, highlight words per network", async ({ page }) => {
    await shell(page);
    await page.keyboard.press("ControlOrMeta+,");
    await page.getByTestId("density-log").click();
    await expect(page.getByTestId("density-log")).toHaveAttribute("aria-checked", "true");
    await page.getByTestId("catch-up-on-launch").getByText("Always Catch-up").click();
    const input = page.getByTestId("highlight-input-jpod");
    await input.fill("orca");
    await input.press("Enter");
    await expect(page.getByTestId("highlight-words")).toContainText("orca");
    await page.getByRole("button", { name: "Stop highlighting orca" }).click();
    await expect(page.getByTestId("highlight-words")).not.toContainText("orca");
  });

  test("trust copy names the protocol basis and never says verified", async ({ page }) => {
    await shell(page);
    await offshore(page);
    await page.getByTestId("kind-pill").click();
    await expect(page.getByTestId("details-dialog")).not.toContainText(/verified|trusted/i);
  });
});
