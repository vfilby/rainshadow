// Renders the trust mockups to 1280x800 PNGs: node render.cjs
const path = require("path");
const { chromium } = require(
  require("path").resolve(__dirname, "../../../../apps/rainshadow-desktop/node_modules/@playwright/test"),
);

const shots = [
  ["mockup-channel.html", "", "channel-dark.png"],
  ["mockup-channel.html", "#light", "channel-light.png"],
  ["mockup-details.html", "", "details-light.png"],
  ["mockup-details.html", "#server", "server-light.png"],
  ["mockup-invite.html", "", "invite-dark.png"],
  ["mockup-invite.html", "#channel", "invite-channel-dark.png"],
];

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 2 });
  const only = process.argv[2];
  for (const [file, hash, out] of shots) {
    if (only && !out.startsWith(only)) continue;
    const url = "file://" + path.join(__dirname, file) + hash;
    await page.goto("about:blank");
    await page.goto(url);
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(__dirname, out) });
    console.log("wrote", out);
  }
  await browser.close();
})();
