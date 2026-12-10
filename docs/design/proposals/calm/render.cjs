// Renders the calm mockups to 1280x800 PNGs. WebKit, because the app runs in WKWebView
// (and only WebKit resolves `ui-serif` to New York). Usage: node render.cjs [name-filter]
const path = require("path");
const { webkit } = require(require("path").resolve(__dirname, "../../../../apps/rainshadow-desktop/node_modules/@playwright/test"));

const shots = [
  ["mockup-channel.html", "theme=dark", "channel-dark.png"],
  ["mockup-channel.html", "theme=light&offline=1", "channel-light-offline.png"],
  ["mockup-thread.html", "theme=dark", "thread-dark.png"],
  ["mockup-thread.html", "theme=light", "thread-light.png"],
  ["mockup-density.html", "theme=dark", "density-dark.png"],
];

(async () => {
  const browser = await webkit.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const only = process.argv[2];
  for (const [file, query, out] of shots) {
    if (only && !out.includes(only)) continue;
    await page.goto("file://" + path.join(__dirname, file) + "?" + query);
    await page.screenshot({ path: path.join(__dirname, out) });
    console.log("wrote", out);
  }
  await browser.close();
})();
