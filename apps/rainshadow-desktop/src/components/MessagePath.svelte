<!--
  The path of one of my messages (trust P3, core C21): Sealed for {names} → In the drop on
  {server}, held 14 days → Read? "rainshadow can't know". Opens from the faint "in the drop"
  word on hover/focus of my own line, or `i` in select mode. Uses `message_path` when the
  backend has it; otherwise what the UI already knows (members, the server's TTL, the line).
-->
<script lang="ts">
  import type { BufferRef, MessagePathDto } from "../lib/api";
  import { andList } from "../lib/conversation";
  import type { UiLine } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import { bufferKey } from "../lib/api";

  let { line, buffer, onclose }: { line: UiLine; buffer: BufferRef; onclose: () => void } = $props();

  const app = useApp();

  let fetched = $state<MessagePathDto | null>(null);

  /** What the UI knows while `message_path` (C21) answers, or if it can't. */
  const p = $derived.by(() => {
    const net = buffer.kind === "status" ? undefined : app.net(buffer.network);
    const url = fetched?.server_url ?? net?.server_url ?? "";
    const members = app.members[bufferKey(buffer)] ?? [];
    let names = fetched?.members_now ?? members.filter((m) => !m.is_me).map((m) => m.nick);
    if (buffer.kind === "query" && names.length === 0) names = [app.view(bufferKey(buffer))?.dto.title ?? "them"];
    return {
      sealed_ms: fetched ? fetched.sent_ms : line.state === "sent" ? line.ts_ms : null,
      sealed_for: names,
      server: url.replace(/^\w+:\/\//, ""),
      held_secs: fetched?.ttl_secs ?? app.servers.find((s) => s.url === url)?.ttl_secs ?? 14 * 86400,
      held_until_ms: fetched?.held_until_ms ?? null,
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
  const days = $derived(Math.round(p.held_secs / 86400));
  let root: HTMLDivElement | undefined = $state();

  $effect(() => {
    const away = (e: MouseEvent) => {
      if (root && !root.contains(e.target as Node) && !(e.target as HTMLElement).closest?.(".path-word")) onclose();
    };
    window.addEventListener("mousedown", away);
    return () => window.removeEventListener("mousedown", away);
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="path"
  role="dialog"
  aria-label="Where this message is"
  bind:this={root}
  data-testid="message-path"
  tabindex="-1"
  onkeydown={(e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onclose();
    }
  }}
  onmouseleave={onclose}
>
  <h4>{line.mine ? "Your message" : `${line.nick}'s message`} at {new Date(line.ts_ms).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })}</h4>
  <ol>
    {#if line.state === "pending"}
      <li class="step wait">
        <span class="dot" aria-hidden="true"></span>
        <span><b>Queued on this Mac.</b> It's sealed and sent when {p.server || "the server"} is back.</span>
      </li>
    {:else}
      <li class="step done">
        <span class="dot" aria-hidden="true"></span>
        <span><b>Sealed</b> for {p.sealed_for.length ? andList([...p.sealed_for, "you"]) : "you"}</span>
        {#if p.sealed_ms}<time class="mono">{hms(p.sealed_ms)}</time>{/if}
      </li>
      <li class="step done">
        <span class="dot" aria-hidden="true"></span>
        <span
          ><b>In the drop</b> on {p.server}, held {days} {days === 1 ? "day" : "days"}{#if p.held_until_ms}
            &#32;(until {new Date(p.held_until_ms).toLocaleDateString("en-GB", { day: "numeric", month: "short" })}){/if}</span
        >
        {#if p.sealed_ms}<time class="mono">{hms(p.sealed_ms)}</time>{/if}
      </li>
    {/if}
    <li class="step unknown">
      <span class="dot" aria-hidden="true"></span>
      <span><b>Read?</b> rainshadow can't know. The server is never told who fetched it.</span>
    </li>
  </ol>
</div>

<style>
  .path {
    position: absolute;
    z-index: 20;
    right: 8px;
    bottom: calc(100% + 4px);
    width: 340px;
    padding: 12px 14px;
    border-radius: var(--radius-lg, 11px);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--elev-2);
    font-size: 12.5px;
    line-height: 1.45;
    font-style: normal;
    white-space: normal;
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
