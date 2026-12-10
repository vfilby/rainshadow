// Renders the annotated evidence plates and the mockups to 1280×800 PNGs in this folder.
//   node render.cjs            (all)
//   node render.cjs mockup-first-run   (only files whose name contains the argument)
const path = require("path");
const { chromium } = require(require("path").resolve(__dirname, "../../../../apps/rainshadow-desktop/node_modules/@playwright/test"));

const DIR = __dirname;
// [html file, #screen, output png, viewport (css px; png is always 1280×800)]
const JOBS = [
  ["annotated.html", "focus", "annotated-1-invite-focus.png"],
  ["annotated.html", "reflow", "annotated-2-zoom-reflow.png"],
  ["annotated.html", "join", "annotated-3-join-ends-in-status.png"],
  ["annotated.html", "main", "annotated-4-main-window.png"],
  ["annotated.html", "create", "annotated-5-create-form.png"],
  ["annotated.html", "offline", "annotated-6-offline.png"],
  ["mockup-first-run.html", "welcome", "mockup-first-run-1-welcome.png"],
  ["mockup-first-run.html", "link", "mockup-first-run-2-link-read.png"],
  ["mockup-first-run.html", "waiting", "mockup-first-run-3-waiting.png"],
  ["mockup-first-run.html", "welcome-light", "mockup-first-run-4-welcome-light.png"],
  ["mockup-invite.html", "who", "mockup-invite-1-who.png"],
  ["mockup-invite.html", "send", "mockup-invite-2-send.png"],
  ["mockup-invite.html", "pending", "mockup-invite-3-pending.png"],
  ["mockup-quickwins.html", "dark", "mockup-quickwins-1-dark.png"],
  ["mockup-quickwins.html", "light", "mockup-quickwins-2-light.png"],
  ["mockup-quickwins.html", "narrow", "mockup-quickwins-3-zoom200.png", { width: 640, height: 400 }],
];

(async () => {
  const only = process.argv[2];
  const browser = await chromium.launch();
  for (const [file, hash, out, vp] of JOBS) {
    if (only && !file.includes(only) && !out.includes(only)) continue;
    const viewport = vp ?? { width: 1280, height: 800 };
    const ctx = await browser.newContext({ viewport, deviceScaleFactor: 1280 / viewport.width });
    const page = await ctx.newPage();
    await page.goto(`file://${path.join(DIR, file)}#${hash}`);
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(DIR, out) });
    await ctx.close();
    console.log(out);
  }
  await browser.close();
})();
