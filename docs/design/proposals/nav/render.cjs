// Renders the nav proposal mockups to 1280x800 PNGs: node render.cjs
const path = require("path");
const { chromium } = require(require("path").resolve(__dirname, "../../../../apps/rainshadow-desktop/node_modules/@playwright/test"));

const shots = [
  ["mockup-layout.html", "", "layout-dark.png"],
  ["mockup-layout.html", "?light", "layout-light.png"],
  ["mockup-layout.html", "?roster", "layout-roster.png"],
  ["mockup-catchup.html", "", "catchup-dark.png"],
  ["mockup-catchup.html", "?light", "catchup-light.png"],
  ["mockup-options.html", "", "options.png"],
];

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1 });
  const only = process.argv[2];
  for (const [file, query, out] of shots) {
    if (only && !out.startsWith(only)) continue;
    await page.goto("file://" + path.join(__dirname, file) + query);
    await page.screenshot({ path: path.join(__dirname, out) });
    console.log("wrote", out);
  }
  await browser.close();
})();
