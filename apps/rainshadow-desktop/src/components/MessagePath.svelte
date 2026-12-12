<!--
  About a message (trust P3, core C21): where it is and who can know what. Opens from the ⓘ
  on a line (hover, focus or selection), `i` in select mode, or ⋯ → About this message.
  Mine: Sealed for {names} → Sent to {server}, kept N days → Read? "rainshadow can't know".
  Others': Written by {nick}, sealed for {names} → Kept on {server} until … → Read? nobody is
  told. Uses `message_path` when the backend has it, else what the UI already knows.

  Positioned in window coordinates from the element that opened it (`anchor`): above it when
  there's room, else below, always inside the window; it closes on scroll or resize.
-->
<script lang="ts">
  import { here } from "../lib/platform";
  import type { BufferRef, MessagePathDto } from "../lib/api";
  import { andList } from "../lib/conversation";
  import type { UiLine } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import { bufferKey } from "../lib/api";

  let { line, buffer, anchor, onclose }: { line: UiLine; buffer: BufferRef; anchor?: HTMLElement; onclose: () => void } = $props();

  const app = useApp();

  let fetched = $state<MessagePathDto | null>(null);

  /** What the UI knows while `message_path` (C21) answers, or if it can't. */
  const p = $derived.by(() => {
    const net = buffer.kind === "status" ? undefined : app.net(buffer.network);
    const url = fetched?.server_url ?? net?.server_url ?? "";
    const members = app.members[bufferKey(buffer)] ?? [];
    let names = fetched?.members_now ?? members.filter((m) => !m.is_me).map((m) => m.nick);
    if (buffer.kind === "query" && names.length === 0) names = [app.view(bufferKey(buffer))?.dto.title ?? "them"];
    const held = fetched?.ttl_secs ?? app.servers.find((s) => s.url === url)?.ttl_secs ?? 14 * 86400;
    return {
      sealed_ms: fetched ? fetched.sent_ms : line.mine && line.state === "sent" ? line.ts_ms : null,
      // everyone who can read it besides me (for others' lines: without the writer, named apart)
      others: line.mine ? names : names.filter((n) => n !== line.nick),
      server: url.replace(/^\w+:\/\//, "") || "the server",
      held_secs: held,
      held_until_ms: fetched?.held_until_ms ?? line.ts_ms + held * 1000,
    };
  });

  $effect(() => {
    if (!line.id) return;
    app.backend.messagePath(buffer, line.id).then(
      (r) => (fetched = r),
      () => {},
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
    {:else if line.mine}
      <li class="step done">
        <span class="dot" aria-hidden="true"></span>
        <span><b>Sealed</b> for {p.others.length ? andList([...p.others, "you"]) : "you"}</span>
        {#if p.sealed_ms}<time class="mono">{hms(p.sealed_ms)}</time>{/if}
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
        <span><b>Written by {line.nick}</b>, sealed for {andList([...p.others, "you"])}</span>
        <time class="mono">{hms(line.ts_ms)}</time>
      </li>
      <li class="step done">
        <span class="dot" aria-hidden="true"></span>
        <span
          ><b>Kept</b> on {p.server} until {day(p.held_until_ms)}, sealed; the server can't open it. Your copy stays on {here()}.</span
        >
      </li>
    {/if}
    <li class="step unknown">
      <span class="dot" aria-hidden="true"></span>
      {#if line.mine}
        <span><b>Read?</b> rainshadow can't know. The server is never told who fetched it.</span>
      {:else}
        <span><b>Read receipts:</b> none. Nobody is told you read it, not {line.nick}, not the server.</span>
      {/if}
    </li>
  </ol>
</div>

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
</style>
