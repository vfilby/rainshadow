<!--
  Command receipt (keys P4, REDESIGN §4): while the composer holds a `/command`, a card above it
  shows the parsed command as you type. Argument pills come from the usage signature (filled ✓,
  current outlined, missing listed); "ready" when the shared parser (rainshadow-commands, the
  same as the terminal app) accepts it. The rows (what happens · who sees what · the person
  affected · what the server sees · undo) come from the command catalog in rainshadow-commands
  (C19, `command_effect`), with the typed nick and channel filled in; commands without catalog
  text show their signature and usage only. Text only: nothing here acts.
-->
<script lang="ts" module>
  /** Command words for the catalog: `kick`, or `network kick` for a subcommand. */
  export function commandName(text: string, help: Array<[string, string]>): { name: string; usage: string | null } {
    const words = text.replace(/^\//, "").split(/\s+/);
    const first = (words[0] ?? "").toLowerCase();
    const usage = help.find(([n]) => n === first)?.[1] ?? null;
    const sub = (words[1] ?? "").toLowerCase();
    if (usage && usage.includes(" | ") && sub) {
      // `/network create … | invite | kick <nick> [reason] | …`: the typed alternative
      const alt = usage
        .replace(/^\/\S+\s*/, "")
        .split(" | ")
        .map((a) => a.trim())
        .find((a) => a.split(/\s+/)[0] === sub);
      if (alt) return { name: `${first} ${sub}`, usage: `/${first} ${alt}` };
    }
    return { name: first, usage };
  }

  export interface Pill {
    label: string;
    value: string | null;
    optional: boolean;
    current: boolean;
  }

  /**
   * Argument pills for a typed command against its usage (`/kick <nick> [#chan] [reason]`).
   * The last argument takes the rest of the line. Null when the usage has alternatives
   * (`/network create … | invite | …`): those show the signature only.
   */
  export function pills(usage: string, typed: string): Pill[] | null {
    const sig = usage.split(/\s{3}\(/)[0]!.trim();
    // `/network kick <nick>`: two command words when the usage is a subcommand's
    const cmdWords = /^\/\S+ [a-z]+(?=\s|$)/.test(sig) && !/^\/\S+ [<[]/.test(sig) ? 2 : 1;
    const rest = sig.split(/\s+/).slice(cmdWords).join(" ");
    if (!rest) return [];
    const parts = [...rest.matchAll(/<([^>]+)>|\[([^\]]+)\]/g)];
    if (parts.length === 0 || rest.replace(/<[^>]+>|\[[^\]]+\]/g, "").trim() !== "") return null;
    const args = typed.replace(cmdWords === 2 ? /^\/\S+\s+\S+\s?/ : /^\/\S+\s?/, "");
    const words = args.length ? args.split(/\s+/) : [];
    const endsInSpace = /\s$/.test(typed);
    const out: Pill[] = [];
    let w = 0;
    for (let i = 0; i < parts.length; i++) {
      const m = parts[i]!;
      const label = (m[1] ?? m[2]!).replace(/^#/, "#");
      const last = i === parts.length - 1;
      let value: string | null = null;
      // an optional #chan only takes a word that looks like a channel
      const wantsChan = /^#/.test(label) && !!m[2];
      if (w < words.length && words[w] !== "" && (!wantsChan || words[w]!.startsWith("#"))) {
        value = last ? words.slice(w).join(" ").trim() : words[w]!;
        w = last ? words.length : w + 1;
      }
      out.push({ label, value: value || null, optional: !!m[2], current: false });
    }
    // the pill being typed: the last filled one unless a space moved on to the next
    const filled = out.map((p) => p.value !== null);
    let cur = filled.lastIndexOf(true);
    if (cur < 0 || (endsInSpace && cur < out.length - 1)) cur = Math.min(out.length - 1, cur + 1);
    if (out[cur]) out[cur]!.current = true;
    return out;
  }

</script>

<script lang="ts">
  import type { CommandEffectDto } from "../lib/api";
  import { errText } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";

  let {
    text,
    help,
    where = "",
  }: { text: string; help: Array<[string, string]>; where?: string } = $props();

  const app = useApp();
  const cmd = $derived(commandName(text, help));
  const name = $derived(cmd.name);
  const usage = $derived(cmd.usage);
  const ps = $derived(usage ? pills(usage, text) : null);

  // The receipt text, with the typed nick and channel filled in (C19).
  const vars = $derived.by((): Array<[string, string]> => {
    const v: Array<[string, string]> = [];
    for (const p of ps ?? []) {
      const k = p.label.replace(/^#/, "").split(/[|\s]/)[0]!;
      if (p.value && ["nick", "chan", "network", "word", "emoji"].includes(k)) v.push([k, p.value]);
    }
    if (where && !v.some(([k]) => k === "chan") && where.startsWith("#")) v.push(["chan", where]);
    return v;
  });
  let fx = $state<CommandEffectDto | null>(null);
  let effectFor = "";
  let eseq = 0;
  $effect(() => {
    const n = name;
    const vs = vars;
    const key = `${n}|${JSON.stringify(vs)}`;
    if (key === effectFor) return;
    effectFor = key;
    const i = ++eseq;
    app.backend.commandEffect(n, vs).then(
      (e) => i === eseq && (fx = e),
      () => i === eseq && (fx = null),
    );
  });

  // The shared parser decides "ready" (never a local guess).
  let parsed = $state<{ ok: boolean; error: string | null; for: string } | null>(null);
  let seq = 0;
  $effect(() => {
    const t = text;
    const n = ++seq;
    app.backend.parseCommand(t).then(
      () => n === seq && (parsed = { ok: true, error: null, for: t }),
      (e) => n === seq && (parsed = { ok: false, error: errText(e), for: t }),
    );
  });
  const ready = $derived(!!parsed && parsed.for === text && parsed.ok);
  const missing = $derived((ps ?? []).filter((p) => !p.optional && !p.value).map((p) => p.label));

  const rows = $derived.by(() => {
    if (!fx || fx.name !== name) return [];
    return fx.rows.map((r) => {
      // "can't be undone: …" / "undo: …": the verdict first, in words
      const m = r.label === "undo" ? /^(can't be undone|only on this device|undo):\s*(.*)$/.exec(r.text) : null;
      return { k: r.label.replace(/^what the server sees$/, "server sees"), lead: m && m[1] !== "undo" ? m[1]! : null, v: m ? m[2]! : r.text };
    });
  });
</script>

<section class="receipt" aria-label="What /{name} will do" data-testid="command-receipt">
  <header>
    <span class="cmd mono">/{name}</span>
    {#if ps && ps.length > 0}
      <span class="pills">
        {#each ps as p, i (i)}
          <span class="pill mono" class:filled={!!p.value} class:current={p.current} class:optional={p.optional} data-testid="receipt-pill">
            <span class="lbl">{p.label}</span>{#if !p.value && p.label === "#chan" && where}<span class="implied" title="this channel, if you don't name one">{where}</span>{/if}{#if p.value}<span class="val">{p.value}</span>{#if !p.current}<span class="ok" aria-label="filled">✓</span>{/if}{/if}
          </span>
        {/each}
      </span>
    {:else if usage}
      <span class="sig mono">{usage.replace(/^\/\S+\s*/, "")}</span>
    {/if}
    <span class="state" data-testid="receipt-state">
      {#if !usage}
        <span class="bad">unknown command · <code>/help</code> lists them</span>
      {:else if ready}
        <span class="ready"><span class="dot" aria-hidden="true"></span>ready <kbd>↩</kbd></span>
      {:else if missing.length > 0}
        <span class="needs">needs {missing.join(", ")}</span>
      {:else if parsed && !parsed.ok && parsed.for === text}
        <span class="needs">{parsed.error}</span>
      {/if}
    </span>
  </header>
  {#if rows.length > 0}
    <dl>
      {#each rows as r (r.k)}
        <div class="row"><dt>{r.k}</dt><dd>{#if r.lead}<b>{r.lead}</b>&nbsp;·&#32;{/if}{r.v}</dd></div>
      {/each}
    </dl>
  {:else if usage && usage.includes("   (")}
    <p class="summary">{usage.split(/\s{3}\(/)[1]!.replace(/\)$/, "")}</p>
  {/if}
  <footer>
    <span><kbd>↩</kbd> run</span>
    <span><kbd>⇥</kbd> next argument</span>
    <span><kbd>esc</kbd> clear</span>
    <span class="by">parsed by rainshadow-commands, same as the terminal app</span>
  </footer>
</section>

<style>
  .receipt {
    margin: 0 0 8px;
    border-radius: var(--radius-lg, 11px);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--elev-2);
    font-size: 12.5px;
    overflow: hidden;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 10px;
    padding: 10px 14px;
  }
  .cmd {
    font-size: 14px;
    font-weight: 600;
    color: var(--fg-strong, var(--fg));
  }
  .pills {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .pill {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    padding: 2px 8px;
    border-radius: var(--radius-sm, 5px);
    border: 1px solid var(--border);
    font-size: 12px;
    color: var(--fg-muted);
  }
  .pill.optional:not(.filled) {
    border-style: dashed;
  }
  .pill.filled .val {
    color: var(--fg);
  }
  .pill.current {
    border-color: var(--accent);
  }
  .ok {
    color: var(--sage);
  }
  .sig {
    color: var(--fg-muted);
    font-size: 12px;
  }
  .state {
    margin-left: auto;
    font-size: 12px;
  }
  .ready {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--sage);
  }
  .ready .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--sage);
  }
  .needs {
    color: var(--fg-muted);
  }
  .bad {
    color: var(--fg-dim);
  }
  dl {
    margin: 0;
    border-top: 1px solid var(--border);
  }
  .row {
    display: grid;
    grid-template-columns: 150px 1fr;
    gap: 12px;
    padding: 8px 14px;
  }
  .row + .row {
    border-top: 1px solid var(--border);
  }
  dt {
    color: var(--fg-muted);
  }
  dd {
    margin: 0;
    color: var(--fg);
    line-height: 1.5;
  }
  dd b {
    font-weight: 600;
  }
  .implied {
    color: var(--fg-muted);
  }
  .summary {
    margin: 0;
    padding: 8px 14px;
    border-top: 1px solid var(--border);
    color: var(--fg-dim);
  }
  footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 16px;
    padding: 8px 14px;
    border-top: 1px solid var(--border);
    color: var(--fg-muted);
    font-size: 12px;
  }
  .by {
    margin-left: auto;
  }
</style>
