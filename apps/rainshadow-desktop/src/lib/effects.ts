// The command receipt's text (C19) for MockBackend: a port of rainshadow-commands'
// `effects::fill` / `Effect::rows` over the raw templates in effects.fixture.json (generated
// by the bridge from the Rust catalog). The real app asks the bridge (`command_effect`).

import type { CommandEffectDto } from "./api";
import fixture from "./effects.fixture.json";

interface Template {
  name: string;
  effect: string;
  seen_by: string;
  person: string | null;
  server_sees: string;
  undo: { kind: "local" | "reversible" | "irreversible"; how: string };
}

const TEMPLATES = (fixture.effects as Array<{ template: Template }>).map((e) => e.template);

/** Neutral words for arguments not typed yet (`effects::DEFAULTS`). */
const DEFAULTS: Array<[string, string]> = [
  ["nick", "this person"],
  ["chan", "this channel"],
  ["network", "this network"],
  ["word", "the word"],
  ["emoji", "the emoji"],
];

/** Put argument values into `text`: `vars` first, then neutral defaults, capitalised at
 *  sentence starts (`effects::fill`). */
export function fill(text: string, vars: Array<[string, string]>): string {
  let out = text;
  for (const [k, v] of [...vars, ...DEFAULTS]) {
    const key = `{${k}}`;
    if (DEFAULTS.some(([d, w]) => d === k && w === v)) {
      const cap = v.charAt(0).toUpperCase() + v.slice(1);
      if (out.startsWith(key)) out = cap + out.slice(key.length);
      for (const sep of [". ", ": "]) out = out.replaceAll(sep + key, sep + cap);
    }
    out = out.replaceAll(key, v);
  }
  return out;
}

function undoLine(u: Template["undo"]): string {
  if (u.kind === "local") return `only on this device; undo: ${u.how}`;
  if (u.kind === "reversible") return `undo: ${u.how}`;
  return `can't be undone: ${u.how}`;
}

/** `command_effect`: the filled receipt for `name` (`kick`, `/network kick`), or null. */
export function commandEffect(name: string, vars: Array<[string, string]>): CommandEffectDto | null {
  const n = name.trim().replace(/^\/+/, "").toLowerCase();
  const t = TEMPLATES.find((x) => x.name === n);
  if (!t) return null;
  const rows = [
    { label: "what happens", text: fill(t.effect, vars) },
    { label: "who sees what", text: fill(t.seen_by, vars) },
  ];
  if (t.person) rows.push({ label: "the person affected", text: fill(t.person, vars) });
  rows.push({ label: "what the server sees", text: fill(t.server_sees, vars) });
  rows.push({ label: "undo", text: fill(undoLine(t.undo), vars) });
  return { name: t.name, preview: fill(t.effect, vars), rows, undo: t.undo.kind };
}
