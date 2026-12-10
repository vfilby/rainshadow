<!--
  Message pane (GUI.md §3): day separators, a "new messages" divider, scroll anchoring
  (stick to the bottom; keep position when older history is prepended), load older on
  scroll-up, error banner, empty/loading states.
-->
<script lang="ts">
  import { tick } from "svelte";
  import { dayKey, dayLabel } from "../lib/format";
  import { mdPlain } from "../lib/markdown";
  import type { BufView, UiLine } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import MessageLine from "./MessageLine.svelte";
  import Mountains from "./Mountains.svelte";

  let { view }: { view: BufView } = $props();

  const app = useApp();
  // Anchor on the view, not its buffer id: a renamed channel (buffer_renamed) is the same
  // view under a new id and keeps its scroll position.
  const key = $derived(view);
  const byId = $derived(new Map(view.lines.filter((l) => l.id).map((l) => [l.id!, l])));
  /** Panel mode (default): replies live in the thread panel, not the channel. */
  const lines = $derived(app.settings.threads_inline ? view.lines : view.lines.filter((l) => !l.reply_to));

  let scroller: HTMLDivElement | undefined = $state();
  let atBottom = true;
  let lastKey: BufView | null = null;
  let lastCount = 0;
  let lastFirst: string | undefined;
  let loadingOlder = false;
  /** Screen-reader announcement: only new incoming lines, never history pages. */
  let announce = $state("");

  function onscroll() {
    const el = scroller;
    if (!el || lastKey !== key) return; // not anchored yet: ignore layout-driven scrolls
    atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    if (el.scrollTop < 80 && view.hasOlder && !view.loading && !loadingOlder) void older();
  }

  async function older() {
    const el = scroller;
    if (!el) return;
    loadingOlder = true;
    const prevH = el.scrollHeight;
    const prevTop = el.scrollTop;
    await app.loadOlder(view);
    await tick();
    el.scrollTop = el.scrollHeight - prevH + prevTop;
    loadingOlder = false;
  }

  // Scroll anchoring: new buffer → divider or bottom; new lines at the end → follow if at bottom.
  $effect(() => {
    const count = lines.length;
    const first = lines[0]?._k;
    const k = key;
    const loaded = view.loaded;
    void tick().then(() => {
      const el = scroller;
      if (!el || !loaded) return;
      if (k !== lastKey) {
        lastKey = k;
        atBottom = true;
        const div = view.dividerKey ? el.querySelector<HTMLElement>(".divider") : null;
        if (div) div.scrollIntoView({ block: "center" });
        else el.scrollTop = el.scrollHeight;
      } else if (count > lastCount && first === lastFirst) {
        if (atBottom) el.scrollTop = el.scrollHeight;
        const last = lines[count - 1];
        if (last && !last.mine && !last.local) {
          announce = last.kind === "notice" ? last.text : `${last.nick}: ${mdPlain(last.text)}`;
        }
      }
      lastCount = count;
      lastFirst = first;
    });
  });

  function jump(id: string) {
    const el = scroller?.querySelector<HTMLElement>(`#msg-${CSS.escape(id)}`);
    if (!el) {
      app.toast("that message is further back; load older history to see it");
      return;
    }
    el.scrollIntoView({ block: "center", behavior: "smooth" });
    el.classList.add("flash");
    setTimeout(() => el.classList.remove("flash"), 1400);
  }

  /** A reply right after its parent, or after another reply to the same parent, doesn't
   *  repeat the quote: a small ↳ marks it instead. */
  function quoteCollapsed(lines: UiLine[], i: number): boolean {
    const l = lines[i]!;
    const prev = lines[i - 1];
    if (!l.reply_to || !prev) return false;
    return prev.id === l.reply_to || prev.reply_to === l.reply_to;
  }

  function showDay(lines: UiLine[], i: number): boolean {
    return i === 0 || dayKey(lines[i - 1]!.ts_ms) !== dayKey(lines[i]!.ts_ms);
  }
</script>

<div class="sr-only" aria-live="polite" aria-atomic="true" data-testid="announce">{announce}</div>
<div class="pane scroll" bind:this={scroller} {onscroll} data-testid="messages" role="region" aria-label="Messages in {view.dto.title}">
  {#if view.banner}
    <div class="banner" role="alert">
      <span>
        {view.banner}
        {#if view.bannerDetail}
          <details class="banner-detail"><summary>Details</summary><code>{view.bannerDetail}</code></details>
        {/if}
      </span>
      <button class="icon-btn" aria-label="Dismiss" onclick={() => { view.banner = null; view.bannerDetail = null; }}>✕</button>
    </div>
  {/if}

  {#if view.dto.id.kind === "status"}
    <div class="status-hero">
      <Mountains size={112} />
      <h2>r a i n s h a d o w</h2>
      <p>Gather where the storm doesn't reach. Private communication sheltered from the clouds.</p>
      <p class="dim">MLS + X-Wing (post-quantum) · dead-drop server · no IDs on the server</p>
      <p class="dim">Global notices and errors land here. <kbd>⌘K</kbd> jumps anywhere, <kbd>/help</kbd> lists commands.</p>
    </div>
  {/if}

  {#if view.hasOlder}
    <div class="older">
      <button class="btn ghost" onclick={older} disabled={view.loading} data-testid="load-older">
        {view.loading ? "loading…" : "Load older messages"}
      </button>
    </div>
  {:else if view.loaded && view.dto.id.kind !== "status" && lines.length > 0}
    <div class="start dim">— start of {view.dto.title} —</div>
  {/if}

  {#if !view.loaded}
    <div class="empty dim" aria-busy="true">loading…</div>
  {:else if lines.length === 0 && view.dto.id.kind !== "status"}
    <div class="empty">
      {#if view.dto.id.kind === "channel"}
        <p><b>{view.dto.title}</b> is quiet.</p>
        <p class="dim">Say something, or <code>/invite &lt;nick&gt;</code> someone in.</p>
      {:else if view.dto.id.kind === "query"}
        <p>This is the start of your query with <b>{view.dto.title}</b>.</p>
      {:else}
        <p class="dim">Network notices (joins, nick changes, ops) appear here.</p>
      {/if}
    </div>
  {/if}

  {#each lines as line, i (line._k)}
    {#if showDay(lines, i)}
      <div class="day" role="separator"><span>{dayLabel(line.ts_ms)}</span></div>
    {/if}
    {#if view.dividerKey === line._k}
      <div class="divider" role="separator" data-testid="new-divider"><span>new messages</span></div>
    {/if}
    <MessageLine
      {line}
      buffer={view.dto.id}
      parent={line.reply_to ? byId.get(line.reply_to) : undefined}
      quote={!quoteCollapsed(lines, i)}
      onjump={jump}
    />
  {/each}
  <div class="tail"></div>
</div>

<style>
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  .pane {
    flex: 1;
    min-height: 0;
    padding: 8px 0 6px;
    background: var(--bg-chat);
  }
  .banner-detail {
    font-size: 11.5px;
    opacity: 0.85;
  }
  .banner-detail summary {
    cursor: pointer;
  }
  .banner-detail code {
    display: block;
    white-space: pre-wrap;
    word-break: break-word;
  }
  .banner {
    position: sticky;
    top: 0;
    z-index: 6;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin: 0 12px 8px;
    padding: 6px 8px 6px 12px;
    border-radius: var(--radius);
    background: var(--danger-soft);
    border: 1px solid color-mix(in srgb, var(--danger) 40%, transparent);
    color: var(--danger);
  }
  .status-hero {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    padding: 36px 24px 18px;
  }
  .status-hero h2 {
    margin: 14px 0 4px;
    font-weight: 300;
    letter-spacing: 0.3em;
  }
  .status-hero p {
    margin: 4px 0;
  }
  .older,
  .start {
    display: flex;
    justify-content: center;
    padding: 6px 0 10px;
    font-size: 12px;
  }
  .empty {
    padding: 40px 24px;
    text-align: center;
  }
  .empty p {
    margin: 4px 0;
  }
  .day,
  .divider {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 10px 16px 6px;
    font-size: 11px;
    font-weight: 650;
    color: var(--fg-faint);
  }
  .day::before,
  .day::after,
  .divider::before,
  .divider::after {
    content: "";
    flex: 1;
    border-top: 1px solid var(--border);
  }
  .divider {
    color: var(--danger);
  }
  .divider::before,
  .divider::after {
    border-color: color-mix(in srgb, var(--danger) 55%, transparent);
  }
  .tail {
    height: 4px;
  }
  .pane :global(.line.flash) {
    animation: flash 1.4s ease-out;
  }
  @keyframes flash {
    0%,
    30% {
      background: var(--accent-soft);
    }
  }
</style>
