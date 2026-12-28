<!--
  Catch-up (nav P1; REDESIGN §5), the GUI's buffer 0 (⌘0). One column per network (stacked
  when there are more than two): For you cards with an inline reply on the selected one, Also
  here (one line per buffer), Notices (the status buffer's job, absorbed). "Done here" marks a
  network read, "Mark all read" everything; Everything / For you only hides the quiet rows.
  Keys: j/k move · r reply · ↵ open · e done with that network. Reading here marks lines read
  on this Mac only.
-->
<script lang="ts">
  import { here } from "../lib/platform";
  import { onMount } from "svelte";
  import { bufferKey, type ChatLineDto } from "../lib/api";
  import { splitMention } from "../lib/conversation";
  import { submit } from "../lib/dispatch";
  import { lineTime, nickColorVar } from "../lib/format";
  import { useApp } from "../lib/state/context";
  import type { BufView } from "../lib/state/app.svelte";
  import { reasonText, whenText, type ForYouItem } from "../lib/state/shell";
  import ChanTitle from "./ChanTitle.svelte";
  import Icon from "./Icon.svelte";
  import Sigil from "./Sigil.svelte";
  import ridge from "../assets/mark-ridge.svg?raw";

  const app = useApp();
  const shell = app.shell;
  const model = $derived(shell.catchUp);
  const cols = $derived(model?.columns ?? []);

  type Entry = { kind: "card"; item: ForYouItem; net: string } | { kind: "also"; view: BufView; net: string };
  const entries = $derived.by(() => {
    const out: Entry[] = [];
    for (const c of cols) {
      for (const it of c.forYou) out.push({ kind: "card", item: it, net: c.net.id });
      if (!shell.forYouOnly) for (const a of c.also) out.push({ kind: "also", view: a.view, net: c.net.id });
    }
    return out;
  });
  const entryKey = (e: Entry) => (e.kind === "card" ? `c:${e.item.key}` : `a:${bufferKey(e.view.dto.id)}`);
  let selKey = $state<string | null>(null);
  const sel = $derived(entries.findIndex((e) => entryKey(e) === selKey));
  let replying = $state<string | null>(null);
  let draft = $state("");
  let replyError = $state<string | null>(null);
  let root: HTMLElement | undefined = $state();

  $effect(() => {
    // keep a selection while there's something to select
    if (entries.length && sel < 0) selKey = entryKey(entries[0]!);
  });

  onMount(() => {
    root?.focus();
  });

  const sinceText = $derived.by(() => {
    const ms = model?.sinceMs;
    if (!ms) return null;
    const w = whenText(ms);
    return /^\d/.test(w) ? `today ${w}` : w;
  });

  function myNick(net: string): string | null {
    return app.myNick(net);
  }

  function select(e: Entry) {
    selKey = entryKey(e);
  }

  async function openEntry(e: Entry) {
    if (e.kind === "card") await shell.open(e.item);
    else await shell.go(bufferKey(e.view.dto.id));
  }

  async function sendReply(it: ForYouItem) {
    const text = draft.trim();
    if (!text) return;
    replyError = null;
    const err = await submit(app, text, { buffer: it.buffer, threadRoot: it.root });
    if (err) {
      replyError = err;
      return;
    }
    draft = "";
    replying = null;
    const v = app.view(bufferKey(it.buffer));
    if (v) await app.markRead(v);
    await shell.refresh();
    root?.focus();
  }

  function move(d: number) {
    if (!entries.length) return;
    const i = sel < 0 ? 0 : (sel + d + entries.length) % entries.length;
    selKey = entryKey(entries[i]!);
    root?.querySelector(`[data-key="${CSS.escape(selKey)}"]`)?.scrollIntoView({ block: "nearest" });
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if ((e.target as HTMLElement).closest("input, textarea")) return;
    const cur = entries[sel];
    switch (e.key) {
      case "j":
      case "ArrowDown":
        e.preventDefault();
        return move(1);
      case "k":
      case "ArrowUp":
        e.preventDefault();
        return move(-1);
      case "r":
        if (cur?.kind === "card") {
          e.preventDefault();
          replying = cur.item.key;
          queueMicrotask(() => root?.querySelector<HTMLInputElement>(".reply input")?.focus());
        }
        return;
      case "Enter":
        if (cur && (e.target as HTMLElement).closest("button") === null) {
          e.preventDefault();
          void openEntry(cur);
        }
        return;
      case "e":
        if (cur) {
          e.preventDefault();
          void shell.doneWith(cur.net);
        }
        return;
    }
  }

  function lineText(l: ChatLineDto): string {
    if (l.file) return `${l.file.name}${l.text ? ` · ${l.text}` : ""}`;
    return l.kind === "action" ? `${l.nick} ${l.text}` : l.text;
  }
</script>

{#snippet line(l: ChatLineDto, net: string, hl: boolean)}
  <div class="ln" class:hl>
    <span class="t" title={new Date(l.ts_ms).toLocaleString()}>{lineTime(l.ts_ms)}</span>
    <span class="n" style:color={nickColorVar(l.nick)}>{l.nick}</span>
    <span class="x">
      {#each splitMention(lineText(l), myNick(net)) as part, i (i)}{#if part.hit}<b class="me">{part.text}</b>{:else}{part.text}{/if}{/each}
    </span>
  </div>
{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<section class="catchup" tabindex="0" bind:this={root} {onkeydown} data-region="catchup" data-testid="catchup" aria-label="Catch-up">
  <header class="head" data-tauri-drag-region>
    <div class="ttl" data-tauri-drag-region>
      <h1 data-testid="buffer-title">Catch-up</h1>
      <p class="sub">
        {#if model && model.newLines > 0}
          {#if sinceText}Since you were last here, <b>{sinceText}</b> · {/if}{model.newLines} new {model.newLines === 1 ? "line" : "lines"} in
          {model.buffers}
          {model.buffers === 1 ? "buffer" : "buffers"}
        {:else}
          Nothing new since you were last here
        {/if}
        <span class="muted"> · from {here()}'s history only</span>
      </p>
    </div>
    <div class="seg" role="radiogroup" aria-label="Show">
      <button role="radio" aria-checked={!shell.forYouOnly} class:on={!shell.forYouOnly} onclick={() => (shell.forYouOnly = false)}>Everything</button>
      <button role="radio" aria-checked={shell.forYouOnly} class:on={shell.forYouOnly} onclick={() => (shell.forYouOnly = true)} data-testid="for-you-only">For you only</button>
    </div>
    <button class="btn" onclick={() => void shell.markAllRead()} disabled={!model || model.newLines === 0 && entries.length === 0} data-testid="mark-all-read">Mark all read</button>
  </header>

  <div class="body scroll">
    {#if model && cols.length === 0 && model.notices.length === 0}
      <div class="empty">
        <span class="ridge" aria-hidden="true">{@html ridge}</span>
        <p class="display">All caught up.</p>
        <p class="muted">Nothing for you, nothing new. New lines show up here and in the sidebar's <b>for you</b> list.</p>
      </div>
    {:else if model}
      <div class="cols" class:stacked={cols.length > 2 || cols.length === 1}>
        {#each cols as c (c.net.id)}
          <section class="col" style:--network-color={shell.netColor(c.net.id)} aria-label={c.net.name} data-testid="catchup-col-{c.net.name}">
            <div class="col-head">
              <span class="ridge-i"><Icon name="ridge" size={16} /></span>
              <h2>{c.net.name}</h2>
              <span class="as">as <b>{c.net.my_nick}</b>{c.net.i_am_op ? " @" : ""}</span>
              <button class="btn small" onclick={() => void shell.doneWith(c.net.id)} data-testid="done-here"><Icon name="check" size={13} />Done here</button>
            </div>

            {#if c.forYou.length}
              <h3 class="label">for you <span class="cnt">{c.forYou.length}</span></h3>
              {#each c.forYou as it (it.key)}
                {@const k = `c:${it.key}`}
                <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
                <div class="card" class:sel={selKey === k} data-key={k} onclick={() => (selKey = k)} data-testid="catchup-card">
                  <div class="card-head">
                    <span class="ct" style:color={it.reason === "direct" ? nickColorVar(it.title) : undefined}>
                      {#if it.root}<Icon name="thread" size={12} />{it.title}{:else}<ChanTitle buffer={it.buffer} title={it.title} />{/if}
                    </span>
                    {#if it.reason !== "direct"}<span class="where">in {it.where}</span>{/if}
                    <span class="why">{reasonText(it)}</span>
                    <button class="open" onclick={() => void shell.open(it)}>open <Icon name="reply" size={12} /></button>
                  </div>
                  {#each it.lines as l, i (l.id ?? i)}
                    {@render line(l, c.net.id, l.mentions_me && it.reason !== "direct")}
                  {:else}
                    <p class="muted small">{it.count} new · open to read</p>
                  {/each}
                  {#if selKey === k || replying === it.key}
                    <form class="reply" onsubmit={(e) => { e.preventDefault(); void sendReply(it); }}>
                      <span class="prompt" style:--network-color={shell.netColor(c.net.id)}><Icon name="ridge" size={12} />{c.net.my_nick}<span class="at">@{c.net.name}</span></span>
                      <input
                        bind:value={draft}
                        placeholder={it.root ? "Reply in the thread…" : `Reply to ${it.title}…`}
                        aria-label="Reply to {it.title}"
                        onfocus={() => (replying = it.key)}
                        onkeydown={(e) => {
                          if (e.key === "Escape") {
                            e.preventDefault();
                            e.stopPropagation();
                            replying = null;
                            root?.focus();
                          }
                        }}
                        data-testid="catchup-reply"
                      />
                      <kbd>r</kbd>
                    </form>
                    {#if replyError && replying === it.key}<p class="error-text">{replyError}</p>{/if}
                  {/if}
                </div>
              {/each}
            {/if}

            {#if !shell.forYouOnly && c.also.length}
              <h3 class="label">also here</h3>
              {#each c.also as a (bufferKey(a.view.dto.id))}
                {@const k = `a:${bufferKey(a.view.dto.id)}`}
                <button class="also" class:sel={selKey === k} class:quiet={a.quiet} data-key={k} onclick={() => void shell.go(bufferKey(a.view.dto.id))} onfocus={() => (selKey = k)} data-testid="catchup-also">
                  <span class="ab">{#if a.view.dto.id.kind === "channel"}<span class="hash"><Sigil secret={a.view.dto.closed} label={a.view.dto.closed ? "secret channel" : undefined} /></span>{a.view.dto.title.replace(/^#/, "")}{:else}{a.view.dto.title}{/if}</span>
                  <span class="al">
                    {#if a.quiet}quiet buffer{#if a.speakers.length} · {a.speakers.join(", ")}{/if}
                    {:else if a.last}<span style:color={nickColorVar(a.last.nick)}>{a.last.nick}:</span> {lineText(a.last)}{/if}
                  </span>
                  <span class="an">{a.newLines} new</span>
                </button>
              {/each}
            {/if}

            {#if !shell.forYouOnly && c.notices.length}
              <h3 class="label">notices</h3>
              {#each c.notices as n, i (i)}
                <div class="notice"><span class="t">{whenText(n.ts_ms)}</span> {n.text}</div>
              {/each}
            {/if}
          </section>
        {/each}
      </div>
      {#if !shell.forYouOnly && model.notices.length}
        <section class="global">
          <h3 class="label">notices from rainshadow</h3>
          {#each model.notices as n, i (i)}
            <div class="notice"><span class="t">{whenText(n.ts_ms)}</span> {n.text}</div>
          {/each}
        </section>
      {/if}
    {:else}
      <p class="muted loading">Reading {here()}'s history…</p>
    {/if}
  </div>

  <footer class="foot">
    <span><kbd>j</kbd><kbd>k</kbd> move</span>
    <span><kbd>r</kbd> reply here</span>
    <span><kbd>↩</kbd> open buffer</span>
    <span><kbd>e</kbd> done with network</span>
    <span class="grow"></span>
    <span class="muted">Reading here marks lines read on {here()} only. Nobody is told.</span>
  </footer>
</section>

<style>
  .catchup {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-chat);
  }
  .catchup:focus-visible {
    box-shadow: none;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: calc(var(--titlebar-h) + 14px) 24px 14px;
    border-bottom: 1px solid var(--border);
  }
  .ttl {
    flex: 1;
    min-width: 0;
  }
  h1 {
    margin: 0;
    font-size: 20px;
    font-weight: 600;
    color: var(--fg-strong);
  }
  .sub {
    margin: 2px 0 0;
    color: var(--fg-dim);
  }
  .sub b {
    color: var(--fg);
  }
  .seg {
    display: inline-flex;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    overflow: hidden;
  }
  .seg button {
    height: 28px;
    padding: 0 12px;
    border: 0;
    background: transparent;
    color: var(--fg-dim);
  }
  .seg button.on {
    background: var(--bg-active);
    color: var(--fg-strong);
  }
  .body {
    flex: 1;
    min-height: 0;
    padding: 18px 24px 24px;
  }
  .cols {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0;
  }
  .cols.stacked {
    grid-template-columns: minmax(0, 860px);
  }
  .col {
    padding: 0 20px 20px 0;
  }
  .cols:not(.stacked) .col + .col {
    padding: 0 0 20px 20px;
    border-left: 1px solid var(--border);
  }
  .col-head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-bottom: 8px;
    border-bottom: 2px solid var(--network-color);
  }
  .ridge-i {
    display: inline-flex;
    color: var(--network-color);
  }
  h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
  }
  .as {
    flex: 1;
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .as b {
    color: var(--fg-dim);
  }
  .btn.small {
    height: 24px;
    padding: 0 10px;
    font-size: var(--text-sm);
    border-radius: 12px;
  }
  h3.label {
    margin: 16px 0 6px;
  }
  .cnt {
    margin-left: 4px;
    font-weight: 400;
  }
  .card {
    margin-bottom: 8px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--bg-raised);
    box-shadow: var(--rim);
  }
  .card.sel {
    border-color: color-mix(in srgb, var(--accent) 60%, var(--border));
    box-shadow: var(--elev-1);
  }
  .card-head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
    white-space: nowrap;
    margin-bottom: 4px;
  }
  .ct {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-weight: 650;
    color: var(--fg-strong);
  }
  .where {
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .why {
    color: var(--accent);
    font-size: var(--text-sm);
  }
  .open {
    margin-left: auto;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    border: 0;
    background: none;
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .open:hover {
    color: var(--fg);
  }
  .ln {
    display: grid;
    grid-template-columns: minmax(44px, max-content) auto 1fr;
    gap: 10px;
    padding: 2px 4px;
    border-radius: var(--radius-sm);
  }
  .ln.hl {
    background: var(--mention-soft);
  }
  .t {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--fg-muted);
    padding-top: 2px;
    white-space: nowrap;
  }
  .n {
    font-weight: 600;
    text-align: right;
    min-width: 6ch;
  }
  .x {
    color: var(--fg);
    overflow-wrap: anywhere;
  }
  .me {
    color: var(--accent);
    font-weight: 600;
  }
  .small {
    font-size: var(--text-sm);
    margin: 2px 0 0;
  }
  .reply {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
    padding: 4px 6px 4px 4px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--bg-sunk);
  }
  .prompt {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--network-color) 16%, transparent);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--fg);
  }
  .prompt :global(.icon) {
    color: var(--network-color);
  }
  .at {
    color: var(--fg-muted);
  }
  .reply input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: transparent;
    height: 24px;
  }
  .reply input:focus-visible {
    box-shadow: none;
  }
  .also {
    width: 100%;
    display: grid;
    grid-template-columns: minmax(80px, 140px) 1fr auto;
    gap: 12px;
    align-items: baseline;
    min-height: 30px;
    padding: 5px 6px;
    border: 0;
    border-bottom: 1px solid var(--border);
    background: transparent;
    text-align: left;
  }
  .also:hover,
  .also.sel {
    background: var(--bg-hover);
  }
  .ab {
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .hash {
    font-family: var(--font-mono);
    font-weight: 400;
    color: var(--fg-muted);
    margin-right: 1px;
  }
  .al {
    color: var(--fg-dim);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .also.quiet .ab,
  .also.quiet .al {
    color: var(--fg-muted);
    font-weight: 400;
  }
  .an {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--fg-muted);
  }
  .notice {
    margin-bottom: 6px;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--rain-soft);
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
  .notice .t {
    margin-right: 6px;
  }
  .global {
    max-width: 860px;
  }
  .empty {
    max-width: 440px;
    margin: 12vh auto 0;
    text-align: center;
    color: var(--fg-muted);
  }
  .empty .ridge {
    display: inline-block;
    width: 140px;
    color: var(--fg-faint);
  }
  .empty .ridge :global(svg) {
    width: 140px;
    height: auto;
  }
  .empty .display {
    margin: 10px 0 4px;
    font-size: var(--text-display);
    color: var(--fg);
  }
  .loading {
    padding: 20px 0;
  }
  .foot {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 8px 24px;
    border-top: 1px solid var(--border);
    font-size: var(--text-sm);
    color: var(--fg-dim);
  }
  .foot kbd {
    margin-right: 3px;
  }
  .grow {
    flex: 1;
  }
  @container window (max-width: 1000px) {
    .cols {
      grid-template-columns: minmax(0, 1fr);
    }
    .cols:not(.stacked) .col + .col {
      padding: 0 0 20px;
      border-left: 0;
    }
  }
</style>
