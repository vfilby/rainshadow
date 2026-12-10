// Renders the mockups to 1280x800 PNGs: node render.cjs
const path = require("path");
const { chromium } = require(require("path").resolve(__dirname, "../../../../apps/rainshadow-desktop/node_modules/@playwright/test"));

const shots = [
  ["mockup-main.html", "", "main-dark.png", "dark"],
  ["mockup-main.html", "#light", "main-light.png", "light"],
  ["mockup-command.html", "#palette", "palette-dark.png", "dark"],
  ["mockup-command.html", "#compose", "compose-dark.png", "dark"],
  ["mockup-command.html", "#compose-light", "compose-light.png", "light"],
  ["mockup-split.html", "", "split-light.png", "light"],
  ["mockup-split.html", "#keys", "keys-dark.png", "dark"],
];

(async () => {
  const only = process.argv.slice(2);
  const browser = await chromium.launch();
  for (const [file, hash, out, scheme] of shots) {
    if (only.length && !only.some((o) => out.includes(o))) continue;
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 2, colorScheme: scheme });
    await page.goto("file://" + path.join(__dirname, file) + hash);
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(__dirname, out) });
    await page.close();
    console.log("wrote", out);
  }
  await browser.close();
})();
