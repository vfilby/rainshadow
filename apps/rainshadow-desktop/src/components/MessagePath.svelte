<!--
  About a message (trust P3, core C21): where it is and who can know what. Opens from the ⓘ
  on a line (hover, focus or selection), `i` in select mode, or ⋯ → About this message.
  Mine: Sealed for the people in {where} at the time → Sent to {server}, kept N days → Read?
  "rainshadow can't know". Others': Written by {nick}, sealed for the people in {where} at the
  time → Kept on {server} until … → Read? nobody is told. "Who was that?" opens who they were,
  from `message_path`: recorded on this device, else a guess said to be one, else unknown.
  Never today's members: someone added since can't open it.

  Positioned in window coordinates from the element that opened it (`anchor`): above it when
  there's room, else below, always inside the window; it closes on scroll or resize.
-->
<script lang="ts">
  import { here, Here } from "../lib/platform";
  import type { BufferRef, MessagePathDto } from "../lib/api";
  import { andList } from "../lib/conversation";
  import type { UiLine } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import { bufferKey } from "../lib/api";

  let { line, buffer, anchor, onclose }: { line: UiLine; buffer: BufferRef; anchor?: HTMLElement; onclose: () => void } = $props();

  const app = useApp();

  let fetched = $state<MessagePathDto | null>(null);
  let fetchFailed = $state(false);
  let whoOpen = $state(false);

  /** What the UI knows while `message_path` (C21) answers, or if it can't. */
  const p = $derived.by(() => {
    const net = buffer.kind === "status" ? undefined : app.net(buffer.network);
    const url = fetched?.server_url ?? net?.server_url ?? "";
    const held = fetched?.ttl_secs ?? app.servers.find((s) => s.url === url)?.ttl_secs ?? 14 * 86400;
    const title = app.view(bufferKey(buffer))?.dto.title;
    return {
      sealed_ms: fetched ? fetched.sent_ms : line.mine && line.state === "sent" ? line.ts_ms : null,
      where: buffer.kind === "channel" && title ? title : buffer.kind === "query" ? "this conversation" : "here",
      server: url.replace(/^\w+:\/\//, "") || "the server",
      held_secs: held,
      held_until_ms: fetched?.held_until_ms ?? line.ts_ms + held * 1000,
    };
  });

  /** Who it was sealed for, in words that say how sure they are. Null while asking. */
  const who = $derived.by((): { names: string | null; how: string } | null => {
    const s = fetched?.sealed_for;
    if (!s) return fetchFailed ? { names: null, how: `${Here()} couldn't look it up.` } : null;
    const list = andList([...s.names, "you"]);
    switch (s.how) {
      case "recorded":
        return { names: list, how: `Recorded on ${here()} at the time.` };
      case "estimated": {
        const since =
          s.changes === 0
            ? "today's members, as this history shows nobody joining or leaving since"
            : s.changes === 1
              ? "today's members with the one join or leave since undone"
              : `today's members with the ${s.changes} joins and leaves since undone`;
        return {
          names: `Probably ${list}.`,
          how: `Not recorded on ${here()}: that's ${since}, so it's wrong if this history is missing any.`,
        };
      }
      case "unknown":
        return {
          names: null,
          how: `Not recorded on ${here()}, and its history can't account for every join and leave since, so it can't say.`,
        };
      case "not_sealed":
        return { names: null, how: "Not sealed yet." };
    }
  });

  $effect(() => {
    if (!line.id) return;
    app.backend.messagePath(buffer, line.id).then(
      (r) => (fetched = r),
      () => (fetchFailed = true),
    );
  });

  const hms = (ms: number) => new Date(ms).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  const day = (ms: number) => new Date(ms).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
  const days = $derived(Math.round(p.held_secs / 86400));
  let root: HTMLDivElement | undefined = $state();

  /** Lift the popover to <body> so no transformed or clipped ancestor can trap it. */
  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return { destroy: () => node.remove() };
  }

  // ----- placement: window coordinates, flipped and clamped -----
  let top = $state(-9999);
  let left = $state(-9999);
  const GAP = 6;
  const MARGIN = 8;

  function place() {
    if (!root) return;
    const box = root.getBoundingClientRect();
    const a = (anchor ?? root.parentElement)?.getBoundingClientRect();
    if (!a) return;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const above = a.top - GAP - box.height;
    top = above >= MARGIN ? above : Math.min(a.bottom + GAP, vh - box.height - MARGIN);
    top = Math.max(MARGIN, top);
    left = Math.min(Math.max(MARGIN, a.right - box.width), vw - box.width - MARGIN);
  }

  $effect(() => {
    void fetched; // re-place when the content grows
    void whoOpen;
    queueMicrotask(place);
  });

  $effect(() => {
    const away = (e: MouseEvent) => {
      if (root && !root.contains(e.target as Node) && !(e.target as HTMLElement).closest?.(".path-word")) onclose();
    };
    const gone = (e: Event) => {
      if (root && e.target instanceof Node && root.contains(e.target)) return;
      onclose();
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      e.preventDefault();
      onclose();
    };
    window.addEventListener("mousedown", away);
    window.addEventListener("keydown", esc, true);
    window.addEventListener("scroll", gone, true);
    window.addEventListener("resize", gone);
    return () => {
      window.removeEventListener("mousedown", away);
      window.removeEventListener("keydown", esc, true);
      window.removeEventListener("scroll", gone, true);
      window.removeEventListener("resize", gone);
    };
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="path"
  role="dialog"
  aria-label="About this message"
  bind:this={root}
  use:portal
  style:top="{top}px"
  style:left="{left}px"
  data-testid="message-path"
  tabindex="-1"
>
  <h4>{line.mine ? "Your message" : `${line.nick}'s message`} at {new Date(line.ts_ms).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })}</h4>
  <ol>
    {#if line.mine && line.state === "pending"}
      <li class="step wait">
        <span class="dot" aria-hidden="true"></span>
        <span><b>Queued on {here()}.</b> It's sealed and sent when {p.server} is back.</span>
      </li>
    {:else if line.mine && line.state === "failed"}
      <li class="step wait">
        <span class="dot" aria-hidden="true"></span>
        <span><b>Not sent.</b> {fetched?.failure ?? line.failure ?? "It failed."} Retry or discard it.</span>
      </li>
    {:else if line.mine}
      <li class="step done">
        <span class="dot" aria-hidden="true"></span>
        <span><b>Sealed</b> for the people in {p.where} at the time {@render whoToggle()}</span>
        {#if p.sealed_ms}<time class="mono">{hms(p.sealed_ms)}</time>{/if}
        {@render whoPanel()}
      </li>
      <li class="step done">
        <span class="dot" aria-hidden="true"></span>
        <span
          ><b>Sent</b> to {p.server}, which keeps the sealed copy {days} {days === 1 ? "day" : "days"} (until {day(p.held_until_ms)}) and can't open it</span
        >
        {#if p.sealed_ms}<time class="mono">{hms(p.sealed_ms)}</time>{/if}
      </li>
    {:else}
      <li class="step done">
        <span class="dot" aria-hidden="true"></span>
        <span><b>Written by {line.nick}</b>, sealed for the people in {p.where} at the time {@render whoToggle()}</span>
        <time class="mono">{hms(line.ts_ms)}</time>
        {@render whoPanel()}
      </li>
      <li class="step done">
        <span class="dot" aria-hidden="true"></span>
        <span
          ><b>Kept</b> on {p.server} until {day(p.held_until_ms)}, sealed; the server can't open it. Your copy stays on {here()}.</span
        >
      </li>
    {/if}
    {#if !(line.mine && line.state === "failed")}
    <li class="step unknown">
      <span class="dot" aria-hidden="true"></span>
      {#if line.mine}
        <span><b>Read?</b> rainshadow can't know. The server is never told who fetched it.</span>
      {:else}
        <span><b>Read receipts:</b> none. Nobody is told you read it, not {line.nick}, not the server.</span>
      {/if}
    </li>
    {/if}
  </ol>
</div>

{#snippet whoToggle()}
  <button
    type="button"
    class="who-toggle"
    aria-expanded={whoOpen}
    aria-controls="sealed-who"
    data-testid="sealed-who-toggle"
    onclick={() => (whoOpen = !whoOpen)}>{whoOpen ? "Hide who" : "Who was that?"}</button
  >
{/snippet}

{#snippet whoPanel()}
  {#if whoOpen}
    <div class="who" id="sealed-who" data-testid="sealed-who">
      {#if who === null}
        Looking it up…
      {:else}
        {#if who.names}<span class="who-names">{who.names}</span>{/if}
        <span class="who-how">{who.how}</span>
      {/if}
    </div>
  {/if}
{/snippet}

<style>
  .path {
    position: fixed;
    z-index: 60;
    width: min(340px, calc(100vw - 16px));
    padding: 12px 14px;
    border-radius: var(--radius-lg, 11px);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--elev-2);
    font-size: 12.5px;
    line-height: 1.45;
    font-style: normal;
    font-weight: 400;
    white-space: normal;
    text-align: left;
  }
  h4 {
    margin: 0 0 8px;
    font-size: 13px;
    font-weight: 600;
  }
  ol {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .step {
    display: grid;
    grid-template-columns: 14px 1fr auto;
    gap: 8px;
    align-items: baseline;
    color: var(--fg-dim);
  }
  .step b {
    color: var(--fg);
    font-weight: 600;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    transform: translateY(-1px);
  }
  .done .dot {
    background: var(--sage);
  }
  .wait .dot {
    background: var(--rain);
  }
  .unknown .dot {
    border: 1.5px dashed var(--fg-muted);
  }
  time {
    font-size: var(--text-xs, 11px);
    color: var(--fg-muted);
  }
  .who-toggle {
    border: none;
    background: none;
    padding: 0;
    font: inherit;
    color: var(--rain);
    text-decoration: underline;
    text-underline-offset: 2px;
    cursor: pointer;
  }
  .who {
    grid-column: 2 / -1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .who-names {
    color: var(--fg);
  }
  .who-how {
    color: var(--fg-muted);
  }
</style>
