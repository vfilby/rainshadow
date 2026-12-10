// Inlines tokens.css and icons.svg into the mockups (so each HTML stays self-contained),
// then screenshots them at 1280x800 in WebKit (the engine Tauri uses on macOS, so ui-serif
// resolves to New York like it will in the app).  node render.cjs
const fs = require("fs");
const path = require("path");
const { webkit } = require(require("path").resolve(__dirname, "../../../../apps/rainshadow-desktop/node_modules/@playwright/test"));

const dir = __dirname;
const tokens = fs.readFileSync(path.join(dir, "tokens.css"), "utf8");
const icons = fs.readFileSync(path.join(dir, "icons.svg"), "utf8");
const mark = fs.readFileSync(path.join(dir, "../../../../assets/rainshadow.svg"), "utf8");
const ridge = fs.readFileSync(path.join(dir, "mark-ridge.svg"), "utf8");

function splice(src, start, end, body) {
  const a = src.indexOf(start), b = src.indexOf(end);
  if (a < 0 || b < 0) return src;
  return src.slice(0, a + start.length) + "\n" + body + "\n" + src.slice(b);
}

const shots = [
  ["mockup-main.html", "", "main-dark.png"],
  ["mockup-main.html", "?theme=light", "main-light.png"],
  ["mockup-main.html", "?state=offline", "offline-dark.png"],
  ["mockup-main.html", "?theme=light&state=empty", "empty-light.png"],
  ["mockup-styleguide.html", "", "styleguide.png", { fullPage: true }],
  ["mockup-styleguide.html", "", "styleguide-top.png"],
];

const only = process.argv[2];
if (only) for (let i = shots.length - 1; i >= 0; i--) if (!shots[i][0].includes(only)) shots.splice(i, 1);

(async () => {
  for (const f of new Set(shots.map((s) => s[0]))) {
    const p = path.join(dir, f);
    let src = fs.readFileSync(p, "utf8");
    src = splice(src, "/* tokens:start */", "/* tokens:end */", tokens);
    src = splice(src, "<!-- icons:start -->", "<!-- icons:end -->", icons);
    src = splice(src, "<!-- mark:start -->", "<!-- mark:end -->", mark);
    src = splice(src, "<!-- ridge:start -->", "<!-- ridge:end -->", ridge);
    fs.writeFileSync(p, src);
  }
  const browser = await webkit.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1 });
  for (const [file, query, out, opts] of shots) {
    await page.goto("file://" + path.join(dir, file) + query);
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(dir, out), ...(opts || {}) });
    console.log("wrote", out);
  }
  await browser.close();
})();
