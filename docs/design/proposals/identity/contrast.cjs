// Palette helper and WCAG contrast check for tokens.css.
// `node contrast.cjs nicks` prints the OKLCH-derived nick ramps;
// `node contrast.cjs` checks every text/background pair the tokens promise.
function oklchToHex(L, C, h) {
  const a = C * Math.cos((h * Math.PI) / 180), b = C * Math.sin((h * Math.PI) / 180);
  const l_ = L + 0.3963377774 * a + 0.2158037573 * b;
  const m_ = L - 0.1055613458 * a - 0.0638541728 * b;
  const s_ = L - 0.0894841775 * a - 1.291485548 * b;
  const l = l_ ** 3, m = m_ ** 3, s = s_ ** 3;
  const rgb = [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
  const f = (x) => {
    x = Math.max(0, Math.min(1, x));
    x = x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055;
    return Math.round(x * 255).toString(16).padStart(2, "0");
  };
  return "#" + rgb.map(f).join("");
}
function lum(hex) {
  const c = [1, 3, 5]
    .map((i) => parseInt(hex.slice(i, i + 2), 16) / 255)
    .map((x) => (x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}
function cr(a, b) {
  const x = lum(a), y = lum(b);
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}
module.exports = { oklchToHex, cr };

const NAMES = ["glacier", "sage", "ochre", "columbine", "red rock", "lichen", "rain", "dusk", "fireweed", "juniper", "sandstone", "twilight"]; // by slot
const HUES = [208, 148, 88, 322, 28, 118, 238, 262, 352, 178, 58, 290]; // by slot

if (require.main === module) {
  if (process.argv[2] === "nicks") {
    const L1 = +(process.argv[3] || 0.8), C1 = +(process.argv[4] || 0.085);
    const L2 = +(process.argv[5] || 0.5), C2 = +(process.argv[6] || 0.105);
    HUES.forEach((h, i) => {
      const d = oklchToHex(L1, C1, h), l = oklchToHex(L2, C2, h);
      console.log(String(i).padStart(2), NAMES[i].padEnd(10), d, cr(d, "#141826").toFixed(2), l, cr(l, "#faf7f0").toFixed(2));
    });
  } else {
    const fs = require("fs");
    const css = fs.readFileSync(__dirname + "/tokens.css", "utf8");
    const block = (sel) => {
      const i = css.indexOf(sel);
      const s = css.indexOf("{", i), e = css.indexOf("\n}", s);
      const vars = {};
      for (const m of css.slice(s, e).matchAll(/--([\w-]+):\s*(#[0-9a-fA-F]{6})/g)) vars[m[1]] = m[2];
      return vars;
    };
    const themes = { dark: block(":root {"), light: block(':root[data-theme="light"]') };
    const pairs = [
      ["fg", "bg-chat", 7], ["fg", "bg-sidebar", 7], ["fg-dim", "bg-chat", 4.5], ["fg-dim", "bg-sidebar", 4.5],
      ["fg-dim", "bg-raised", 4.5], ["fg-faint", "bg-chat", 3], ["fg-muted", "bg-chat", 4.5], ["fg-muted", "bg-sidebar", 4.5],
      ["accent", "bg-chat", 4.5], ["accent", "bg-sidebar", 4.5], ["accent-fg", "accent", 4.5], ["link", "bg-chat", 4.5],
      ["rain", "bg-chat", 4.5], ["sage", "bg-chat", 4.5], ["danger", "bg-chat", 4.5], ["fg", "bg-active", 7],
      ["fg-strong", "bg-active", 7], ["border-strong", "bg-chat", 1.5],
    ];
    for (const [t, v] of Object.entries(themes)) {
      console.log(`-- ${t}`);
      for (const [a, b, min] of pairs) {
        if (!v[a] || !v[b]) { console.log(`   missing ${a}/${b}`); continue; }
        const r = cr(v[a], v[b]);
        console.log(`${r >= min ? "ok  " : "FAIL"} ${a.padEnd(13)} on ${b.padEnd(11)} ${r.toFixed(2)} (min ${min})`);
      }
      for (let i = 0; i < 12; i++) {
        const r = cr(v[`nick-${i}`], v["bg-chat"]), r2 = cr(v[`nick-${i}`], v["bg-sidebar"]);
        console.log(`${Math.min(r, r2) >= 4.5 ? "ok  " : "FAIL"} nick-${i} ${NAMES[i].padEnd(10)} ${r.toFixed(2)} / sidebar ${r2.toFixed(2)}`);
      }
    }
  }
}
