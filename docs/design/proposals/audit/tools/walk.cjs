// Walks the real UI (MockBackend via `npx vite --port 1533` in apps/rainshadow-desktop) through the
// core flows, screenshots each step into ../shots/, and records measurements into ../shots/walk.json:
// tab order, focus visibility, hit targets, unnamed controls, reduced-motion behaviour, reflow.
//   node tools/walk.cjs
const path = require("path");
const fs = require("fs");
const { chromium } = require(require("path").resolve(__dirname, "../../../../../apps/rainshadow-desktop/node_modules/@playwright/test"));

const BASE = process.env.BASE || "http://localhost:1533";
const SHOTS = path.join(__dirname, "../shots");
fs.mkdirSync(SHOTS, { recursive: true });
const report = { steps: [], errors: [] };

async function shot(page, name) {
  await page.waitForTimeout(250);
  await page.screenshot({ path: path.join(SHOTS, `${name}.png`) });
  report.steps.push(name);
}

/** Tab through the page N times, recording what gets focus and whether a focus indicator is visible. */
async function tabOrder(page, n, label) {
  const seq = [];
  for (let i = 0; i < n; i++) {
    await page.keyboard.press("Tab");
    seq.push(
      await page.evaluate(() => {
        const el = document.activeElement;
        if (!el || el === document.body) return { name: "(body)" };
        const cs = getComputedStyle(el);
        const r = el.getBoundingClientRect();
        const name = (el.getAttribute("aria-label") || el.textContent || el.getAttribute("placeholder") || "").trim().replace(/\s+/g, " ").slice(0, 50);
        const ring = cs.boxShadow !== "none" || (cs.outlineStyle !== "none" && parseFloat(cs.outlineWidth) > 0);
        const visible = r.width > 0 && r.height > 0 && cs.opacity !== "0" && cs.visibility !== "hidden";
        // opacity:0 ancestors (hover-revealed toolbars)
        let a = el, hiddenByAncestor = false;
        while (a) {
          if (getComputedStyle(a).opacity === "0") hiddenByAncestor = true;
          a = a.parentElement;
        }
        return { tag: el.tagName.toLowerCase(), name, ring, visible: visible && !hiddenByAncestor, testid: el.getAttribute("data-testid") };
      }),
    );
  }
  report[`tab_${label}`] = seq;
  return seq;
}

/** Every interactive element: size (WCAG 2.5.8 target ≥ 24×24 or spaced), accessible name. */
async function targets(page, label) {
  const res = await page.evaluate(() => {
    const els = [...document.querySelectorAll("button, a[href], input:not([type=hidden]), textarea, select, summary, [role=button], [tabindex]:not([tabindex='-1'])")];
    return els
      .map((el) => {
        const r = el.getBoundingClientRect();
        const cs = getComputedStyle(el);
        if (r.width === 0 || r.height === 0 || cs.visibility === "hidden" || cs.display === "none") return null;
        const labelled = el.getAttribute("aria-label") || el.getAttribute("aria-labelledby") || el.getAttribute("title");
        const text = (el.textContent || "").trim();
        const lbl = el.id ? document.querySelector(`label[for="${el.id}"]`) : el.closest("label");
        const name = (el.getAttribute("aria-label") || text || el.getAttribute("title") || (lbl && lbl.textContent.trim()) || el.getAttribute("placeholder") || "").replace(/\s+/g, " ").slice(0, 40);
        // glyph-only names: text with no letters and no aria-label
        const glyphOnly = !el.getAttribute("aria-label") && text && !/[A-Za-z0-9]/.test(text);
        return {
          tag: el.tagName.toLowerCase(),
          name,
          w: Math.round(r.width),
          h: Math.round(r.height),
          small: r.width < 24 || r.height < 24,
          unnamed: !name,
          glyphOnly,
          titleOnly: !el.getAttribute("aria-label") && !text && !!el.getAttribute("title"),
          testid: el.getAttribute("data-testid"),
          x: Math.round(r.x),
          y: Math.round(r.y),
        };
      })
      .filter(Boolean);
  });
  report[`targets_${label}`] = {
    total: res.length,
    small: res.filter((t) => t.small),
    unnamed: res.filter((t) => t.unnamed),
    glyphOnly: res.filter((t) => t.glyphOnly),
  };
  return res;
}

async function step(name, fn) {
  try {
    await fn();
  } catch (e) {
    report.errors.push(`${name}: ${String(e).split("\n")[0]}`);
  }
}

(async () => {
  const browser = await chromium.launch();
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: "dark", deviceScaleFactor: 2 });
  const page = await ctx.newPage();

  // ---- first run: choose → create ----
  await step("first-run", async () => {
    await page.goto(`${BASE}/?fresh&empty`);
    await page.getByTestId("first-run").waitFor();
    await shot(page, "01-first-run");
    report.firstRunHeading = await page.evaluate(() => document.querySelector("h1")?.textContent);
    await tabOrder(page, 4, "first_run");
    await page.getByTestId("choose-create").click();
    await shot(page, "02-create-form");
    report.createFormHeight = await page.evaluate(() => document.querySelector(".card")?.getBoundingClientRect().height);
    report.createFormScroll = await page.evaluate(() => {
      const m = document.querySelector("main.first");
      return m ? { scroll: m.scrollHeight, client: m.clientHeight } : null;
    });
    await page.getByTestId("create-network-submit").click();
    await shot(page, "03-create-empty-submit");
    report.createEmptyError = await page.locator("[data-testid=create-error]").textContent().catch(() => null);
    report.createErrorFocus = await page.evaluate(() => document.activeElement?.getAttribute("data-testid") || document.activeElement?.tagName);
    // an invite link pasted into create (common mix-up)
    await page.getByTestId("creation-link").fill("rainshadow://rain.example.org/join?v=3&tls=1&s=abc&fp=Wsb4oHXKp4LPeECH2HAqDA");
    await page.getByTestId("network-name").fill("corvidae");
    await page.getByTestId("network-nick").fill("huginn");
    await page.getByTestId("create-network-submit").click();
    await shot(page, "04-create-wrong-link");
    await page.getByTestId("creation-link").fill("rainshadow://rain.example.org/create?v=3&tls=1&t=Tk_9-a");
    await page.getByTestId("create-network-submit").click();
    await page.getByTestId("shell").waitFor();
    await shot(page, "05-after-create");
    // invite straight away (⌘I)
    await page.keyboard.press("Meta+i");
    await page.getByTestId("invite-dialog").waitFor();
    await shot(page, "06-invite-dialog");
    report.inviteLink = await page.getByTestId("invite-link").inputValue();
    report.inviteFocus = await page.evaluate(() => document.activeElement?.getAttribute("data-testid") || document.activeElement?.tagName);
    await tabOrder(page, 8, "invite_dialog");
    await page.keyboard.press("Escape");
  });

  // ---- first run: join with link → waiting ----
  await step("join", async () => {
    await page.goto(`${BASE}/?fresh&empty&joindelay=600000`);
    await page.getByTestId("choose-join").click();
    await shot(page, "07-join-form");
    await page.getByTestId("join-link").fill(report.inviteLink || "rainshadow://rain.example.org/join?v=3&tls=1&s=abc&fp=Wsb4oHXKp4LPeECH2HAqDA");
    await page.getByTestId("join-nick").fill("muninn");
    await shot(page, "08-join-filled");
    await page.getByTestId("join-submit").click();
    await page.getByTestId("join-waiting").waitFor();
    await shot(page, "09-join-waiting");
  });

  // ---- startup error (data dir locked) and unlock ----
  await step("locked", async () => {
    await page.goto(`${BASE}/?fresh&locked`);
    await page.getByTestId("startup-error").waitFor();
    await shot(page, "10-locked-datadir");
    await page.goto(`${BASE}/?fresh&encrypted`);
    await page.getByTestId("unlock").waitFor();
    await shot(page, "11-unlock");
    await page.getByTestId("unlock-passcode").fill("wrong");
    await page.getByTestId("unlock-submit").click();
    await page.getByTestId("unlock-error").waitFor();
    await shot(page, "12-unlock-wrong");
  });

  // ---- main window ----
  await step("main", async () => {
    await page.goto(`${BASE}/?fresh&botdelay=50`);
    await page.getByTestId("shell").waitFor();
    await page.waitForTimeout(400);
    await shot(page, "20-main");
    await targets(page, "main");
    // keyboard: from the composer, how many Tabs to reach a message action?
    await page.getByTestId("composer").focus();
    const seq = await tabOrder(page, 40, "main_from_composer");
    report.reachedMessageAction = seq.some((s) => /^act-/.test(s.testid || ""));
    report.hiddenFocus = seq.filter((s) => !s.visible).map((s) => s.name || s.testid);
    report.noRing = seq.filter((s) => s.visible && !s.ring).map((s) => s.name || s.testid);
    // focus on the sidebar network "⋯" (opacity 0 until hover)
    await page.locator(".net-more").first().focus();
    await shot(page, "21-net-more-focus");
  });

  await step("hover-actions", async () => {
    const line = page.getByTestId("line").filter({ hasText: "GroupInfo" }).first();
    await line.hover();
    await shot(page, "22-hover-actions");
    report.hoverTargets = await page.evaluate(() =>
      [...document.querySelectorAll(".line:hover .actions button")].map((b) => {
        const r = b.getBoundingClientRect();
        return { name: b.getAttribute("aria-label"), w: Math.round(r.width), h: Math.round(r.height) };
      }),
    );
    await line.getByTestId("act-react").click();
    await page.getByTestId("reaction-picker").waitFor();
    await shot(page, "23-reaction-picker");
    await page.keyboard.press("Tab");
    await page.keyboard.press("Enter");
    await page.waitForTimeout(200);
    await shot(page, "24-reacted");
    report.reactionChipNames = await page.$$eval("[data-testid=reaction]", (els) => els.map((e) => e.getAttribute("aria-label") || e.textContent.trim()));
  });

  await step("thread", async () => {
    await page.getByTestId("thread-link").first().click();
    await page.getByTestId("thread-panel").waitFor();
    report.threadFocus = await page.evaluate(() => document.activeElement?.getAttribute("data-testid") || document.activeElement?.tagName);
    await shot(page, "25-thread");
    await page.keyboard.press("Escape");
  });

  await step("new-closed-channel", async () => {
    await page.keyboard.press("Meta+t");
    await page.getByTestId("new-channel-dialog").waitFor();
    await page.getByTestId("channel-name").fill("nest");
    await page.getByTestId("channel-closed").check();
    await shot(page, "26-new-closed-channel");
    await page.getByTestId("create-channel").click();
    await page.waitForTimeout(300);
    await shot(page, "27-closed-created");
    await page.getByTestId("invite-to-channel").click();
    await page.waitForTimeout(200);
    await shot(page, "28-invite-to-channel");
    await page.keyboard.press("Escape");
  });

  await step("attach", async () => {
    await page.getByTestId("buf-#general").click().catch(() => page.locator("[data-testid^=buf-]").first().click());
    const png = Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAYAAAAf8/9hAAAAKElEQVR42mNkYPhfz0AEYBxVSF+FjP8ZGBgYGRmJUcgwqpBuCikWAgDp3wsR9N1n3wAAAABJRU5ErkJggg==",
      "base64",
    );
    await page.getByTestId("file-input").setInputFiles([
      { name: "roost-map.png", mimeType: "image/png", buffer: png },
      { name: "minutes-2026-12-08.pdf", mimeType: "application/pdf", buffer: Buffer.alloc(48000, 1) },
    ]);
    await page.getByTestId("composer").fill("the map and last night's minutes");
    await shot(page, "29-attach-staged");
    await page.getByTestId("composer").press("Enter");
    await page.waitForTimeout(800);
    await shot(page, "30-attach-sent");
  });

  await step("settings-search", async () => {
    await page.keyboard.press("Meta+,");
    await page.waitForTimeout(200);
    await shot(page, "31-settings");
    await targets(page, "settings");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Meta+f");
    await page.getByTestId("search-input").fill("epoch");
    await page.waitForTimeout(300);
    await shot(page, "32-search");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Meta+k");
    await page.waitForTimeout(150);
    await shot(page, "33-palette");
    report.paletteA11y = await page.evaluate(() => {
      const i = document.querySelector("[data-testid=switcher-input]");
      return i ? { role: i.getAttribute("role"), ac: i.getAttribute("aria-activedescendant"), controls: i.getAttribute("aria-controls"), expanded: i.getAttribute("aria-expanded") } : null;
    });
    await page.keyboard.press("Escape");
    // composer slash autocomplete semantics
    await page.getByTestId("composer").fill("/jo");
    await page.waitForTimeout(150);
    await shot(page, "34-composer-ac");
    report.composerA11y = await page.evaluate(() => {
      const t = document.querySelector("[data-testid=composer]");
      return { role: t.getAttribute("role"), ac: t.getAttribute("aria-activedescendant"), controls: t.getAttribute("aria-controls"), expanded: t.getAttribute("aria-expanded") };
    });
    await page.getByTestId("composer").fill("");
  });

  await step("offline", async () => {
    await page.goto(`${BASE}/?fresh&botdelay=50&offline`);
    await page.getByTestId("offline-banner").waitFor();
    for (const t of ["on the train, no signal", "will this go through?"]) {
      await page.getByTestId("composer").fill(t);
      await page.getByTestId("composer").press("Enter");
    }
    await page.evaluate(async () => {
      const m = globalThis.__rainshadowMock;
      const q = await m.outbox();
      m.failPending(q[1].id, "server rejected it (payload too large)");
    });
    await page.waitForTimeout(300);
    await shot(page, "35-offline-queued");
    report.offlineLive = await page.evaluate(() => document.querySelector("[data-testid=offline-banner]")?.getAttribute("aria-live"));
    // retry-in countdown re-announces every second inside a polite live region
    await page.getByTestId("composer").fill("/join #brand-new");
    await page.getByTestId("composer").press("Enter");
    await page.waitForTimeout(200);
    await shot(page, "36-offline-action");
  });

  // ---- reduced motion ----
  await step("reduced-motion", async () => {
    const rm = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: "dark", reducedMotion: "reduce" });
    const p = await rm.newPage();
    await p.goto(`${BASE}/?fresh&botdelay=50`);
    await p.getByTestId("shell").waitFor();
    await p.keyboard.press("Meta+,");
    await p.waitForTimeout(50);
    report.reducedMotion = await p.evaluate(() => {
      const anim = (sel) => {
        const el = document.querySelector(sel);
        return el ? getComputedStyle(el).animationName + " " + getComputedStyle(el).animationDuration : "(absent)";
      };
      return { backdrop: anim(".backdrop"), sheet: anim(".sheet") };
    });
    await p.keyboard.press("Escape");
    await p.goto(`${BASE}/?fresh&empty&joindelay=600000`);
    await p.getByTestId("choose-join").click();
    await p.getByTestId("join-link").fill("rainshadow://rain.example.org/join?v=3&tls=1&s=abc&fp=Wsb4oHXKp4LPeECH2HAqDA");
    await p.getByTestId("join-nick").fill("muninn");
    await p.getByTestId("join-submit").click();
    await p.getByTestId("join-waiting").waitFor();
    report.reducedMotion.spinner = await p.evaluate(() => getComputedStyle(document.querySelector(".spinner")).animationName);
    await rm.close();
  });

  // ---- reflow: 200% zoom ≈ 640×400 CSS px ----
  await step("reflow", async () => {
    const z = await browser.newContext({ viewport: { width: 640, height: 400 }, colorScheme: "dark", deviceScaleFactor: 2 });
    const p = await z.newPage();
    await p.goto(`${BASE}/?fresh&botdelay=50`);
    await p.getByTestId("shell").waitFor();
    await p.waitForTimeout(300);
    await p.screenshot({ path: path.join(SHOTS, "40-zoom200.png") });
    report.reflow = await p.evaluate(() => {
      const c = document.querySelector(".center").getBoundingClientRect();
      return { centerWidth: Math.round(c.width), docScrollW: document.documentElement.scrollWidth };
    });
    await z.close();
  });

  // ---- light theme, main + first run, for contrast evidence ----
  await step("light", async () => {
    const l = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: "light", deviceScaleFactor: 2 });
    const p = await l.newPage();
    await p.goto(`${BASE}/?fresh&botdelay=50`);
    await p.getByTestId("shell").waitFor();
    await p.waitForTimeout(300);
    await p.screenshot({ path: path.join(SHOTS, "41-light-main.png") });
    await l.close();
  });

  await browser.close();
  fs.writeFileSync(path.join(SHOTS, "walk.json"), JSON.stringify(report, null, 2));
  console.log(JSON.stringify({ steps: report.steps.length, errors: report.errors }, null, 2));
})();
