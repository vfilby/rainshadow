// Measures WCAG 2.2 contrast for the token pairs the app actually uses, straight from app.css.
//   node tools/contrast.cjs > contrast.md
const fs = require("fs");
const path = require("path");
const css = fs.readFileSync(path.join(__dirname, "../../../../../apps/rainshadow-desktop/src/app.css"), "utf8");

function block(re) {
  const m = re.exec(css);
  return m ? m[1] : "";
}
function tokens(src) {
  const t = {};
  for (const m of src.matchAll(/--([\w-]+):\s*([^;]+);/g)) t[m[1]] = m[2].trim();
  return t;
}
const dark = tokens(block(/:root \{([\s\S]*?)\n\}/));
const light = { ...dark, ...tokens(block(/:root\[data-theme="light"\] \{([\s\S]*?)\n\}/)) };
const resolve = (t, v) => {
  let s = v;
  for (let i = 0; i < 5; i++) {
    const m = /^var\(--([\w-]+)\)$/.exec(s);
    if (!m) break;
    s = t[m[1]];
  }
  return s;
};
function parse(c) {
  c = c.trim();
  let m = /^#([0-9a-f]{6})$/i.exec(c);
  if (m) return [parseInt(m[1].slice(0, 2), 16), parseInt(m[1].slice(2, 4), 16), parseInt(m[1].slice(4, 6), 16), 1];
  m = /^rgba?\(([^)]+)\)$/.exec(c);
  if (m) {
    const p = m[1].split(",").map((x) => parseFloat(x));
    return [p[0], p[1], p[2], p[3] ?? 1];
  }
  throw new Error("color " + c);
}
const over = (fg, bg) => [0, 1, 2].map((i) => fg[i] * fg[3] + bg[i] * (1 - fg[3])).concat(1);
const lum = (c) => {
  const f = (v) => {
    v /= 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
};
const ratio = (a, b) => {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};

// [where it's used, fg token, bg token ("soft/base" composites a translucent token), required ratio]
const pairs = [
  ["body text on chat", "fg", "bg-chat", 4.5],
  ["dim text (topic, sidebar rows) on chat", "fg-dim", "bg-chat", 4.5],
  ["dim text on sidebar", "fg-dim", "bg-sidebar", 4.5],
  ["faint text (timestamps, 11px) on chat", "fg-faint", "bg-chat", 4.5],
  ["faint text (section labels, 10.5px) on sidebar", "fg-faint", "bg-sidebar", 4.5],
  ["faint text (⌘K box, placeholders) on sunk", "fg-faint", "bg-sunk", 4.5],
  ["faint text on raised (dialog 'or type …')", "fg-faint", "bg-raised", 4.5],
  ["faint text on hovered line", "fg-faint", "bg-hover", 4.5],
  ["dim text on active sidebar row / unread badge", "fg-dim", "bg-active", 4.5],
  ["accent link (thread link, 12px) on chat", "accent", "bg-chat", 4.5],
  ["primary button text (accent-fg on accent)", "accent-fg", "accent", 4.5],
  ["mention badge (ink on mention)", "ink", "mention", 4.5],
  ["danger text on chat ('new messages', errors)", "danger", "bg-chat", 4.5],
  ["danger text on raised (dialog errors)", "danger", "bg-raised", 4.5],
  ["danger on danger-soft (buffer error banner)", "danger", "danger-soft/bg-chat", 4.5],
  ["fg-strong on warn-soft (offline banner)", "fg-strong", "warn-soft/bg", 4.5],
  ["text on mention-soft line", "fg", "mention-soft/bg-chat", 4.5],
  ["ok dot, non-text, on sidebar", "ok", "bg-sidebar", 3],
  ["input border, non-text, on sunk", "border-strong", "bg-sunk", 3],
  ["input/card border, non-text, on raised", "border-strong", "bg-raised", 3],
  ["reaction chip border, non-text, on chat", "border-strong", "bg-chat", 3],
  ["focus ring (accent), non-text, on chat", "accent", "bg-chat", 3],
  ["focus ring (accent), non-text, on sidebar", "accent", "bg-sidebar", 3],
  ["mention bar, non-text, on mention-soft", "mention", "mention-soft/bg-chat", 3],
];
for (let i = 0; i < 12; i++) pairs.push([`nick-${i} (13px bold) on chat`, `nick-${i}`, "bg-chat", 4.5]);

const out = ["# Contrast, measured from app.css (WCAG 2.2: 4.5:1 text, 3:1 non-text)"];
const fails = { dark: 0, light: 0 };
for (const [name, t] of [["dark", dark], ["light", light]]) {
  out.push(`\n## ${name}\n`);
  out.push("| where | fg | bg | ratio | need | |");
  out.push("|---|---|---|---|---|---|");
  for (const [label, f, b, need] of pairs) {
    let bg;
    if (b.includes("/")) {
      const [soft, base] = b.split("/");
      bg = over(parse(resolve(t, t[soft])), parse(resolve(t, t[base])));
    } else bg = parse(resolve(t, t[b]));
    const fg = over(parse(resolve(t, t[f])), bg);
    const r = ratio(fg, bg);
    if (r < need) fails[name]++;
    out.push(`| ${label} | \`--${f}\` | \`--${b}\` | ${r.toFixed(2)} | ${need} | ${r >= need ? "pass" : "**FAIL**"} |`);
  }
}
out.push(`\nFailures: dark ${fails.dark}, light ${fails.light} of ${pairs.length} pairs each.`);
console.log(out.join("\n"));
