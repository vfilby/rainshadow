// Targeted probes the walk can't express as one linear flow: join waiting, focus behind the
// invite sheet, Tab in the composer, reduced motion on the join spinner.
const path = require("path");
const { chromium } = require(require("path").resolve(__dirname, "../../../../../apps/rainshadow-desktop/node_modules/@playwright/test"));
const BASE = process.env.BASE || "http://localhost:1533";
const SHOTS = path.join(__dirname, "../shots");
const LINK = "rainshadow://rain.example.org/join?v=3&tls=1&s=ncf6wYThraNp3Hvw6g3zECqKhSQwhfk-zBzUoVwStal&fp=TmUAlDh1NMWtbQSxQ7rctC";

(async () => {
  const browser = await chromium.launch();
  const out = {};
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: "dark", deviceScaleFactor: 2, reducedMotion: "reduce" });
  const page = await ctx.newPage();

  // join → waiting (reduced motion on, to check the spinner)
  await page.goto(`${BASE}/?fresh&empty&joindelay=600000`);
  await page.getByTestId("choose-join").click();
  await page.getByTestId("join-link").fill(LINK);
  await page.getByTestId("join-nick").fill("muninn");
  await page.getByTestId("join-submit").click();
  await page.waitForTimeout(1500);
  await page.screenshot({ path: path.join(SHOTS, "09-join-waiting.png") });
  out.afterJoin = await page.evaluate(() => ({
    testids: [...document.querySelectorAll("[data-testid]")].map((e) => e.getAttribute("data-testid")).slice(0, 30),
    spinner: [...document.querySelectorAll(".spinner")].map((s) => getComputedStyle(s).animationName + " " + getComputedStyle(s).animationDuration),
  }));

  // invite sheet: where is focus, and where does typing go?
  await page.goto(`${BASE}/?fresh&botdelay=50`);
  await page.getByTestId("shell").waitFor();
  await page.getByTestId("composer").click();
  await page.keyboard.press("Meta+i");
  await page.getByTestId("invite-dialog").waitFor();
  await page.waitForTimeout(400);
  out.inviteFocus = await page.evaluate(() => document.activeElement?.getAttribute("data-testid"));
  await page.keyboard.type("oops");
  out.composerBehindSheet = await page.getByTestId("composer").inputValue();
  await page.keyboard.press("Tab");
  out.afterTabInInvite = await page.evaluate(() => document.activeElement?.getAttribute("data-testid") || document.activeElement?.tagName);
  await page.screenshot({ path: path.join(SHOTS, "13-invite-focus-behind.png") });
  await page.keyboard.press("Escape");
  out.inviteOpenAfterEsc = await page.getByTestId("invite-dialog").isVisible().catch(() => false);

  // settings sheet focus, for comparison
  await page.keyboard.press("Meta+,");
  await page.waitForTimeout(300);
  out.settingsFocus = await page.evaluate(() => document.activeElement?.getAttribute("data-testid") || document.activeElement?.tagName + "." + document.activeElement?.className);
  await page.keyboard.press("Escape");

  // composer: does Tab / Shift+Tab ever leave?
  await page.getByTestId("composer").fill("");
  await page.getByTestId("composer").focus();
  await page.keyboard.press("Shift+Tab");
  out.shiftTabFromEmptyComposer = await page.evaluate(() => document.activeElement?.getAttribute("data-testid"));
  await page.getByTestId("composer").fill("hi lenore");
  await page.keyboard.press("Tab");
  out.tabWithText = await page.evaluate(() => document.activeElement?.getAttribute("data-testid"));
  await page.keyboard.press("Escape");
  await page.keyboard.press("Tab");
  out.tabAfterEsc = await page.evaluate(() => document.activeElement?.getAttribute("data-testid"));

  // a line's toolbar: reachable by keyboard from the sidebar side?
  await page.getByTestId("open-switcher").focus();
  const seq = [];
  for (let i = 0; i < 30; i++) {
    await page.keyboard.press("Tab");
    seq.push(await page.evaluate(() => {
      const el = document.activeElement;
      let a = el, hidden = false;
      while (a) { if (getComputedStyle(a).opacity === "0") hidden = true; a = a.parentElement; }
      return (el.getAttribute("data-testid") || el.getAttribute("aria-label") || el.textContent.trim().slice(0, 24)) + (hidden ? " [INVISIBLE]" : "");
    }));
  }
  out.tabFromSwitcher = seq;
  // screenshot of a focused but invisible control
  await page.locator(".net-more").first().focus();
  await page.screenshot({ path: path.join(SHOTS, "21-net-more-focus.png"), clip: { x: 0, y: 40, width: 260, height: 120 } });

  // nicklist popover + whois
  await page.getByTestId("nick-lenore").click().catch(() => {});
  await page.waitForTimeout(200);
  await page.screenshot({ path: path.join(SHOTS, "37-nick-popover.png") });

  console.log(JSON.stringify(out, null, 2));
  await browser.close();
})();
