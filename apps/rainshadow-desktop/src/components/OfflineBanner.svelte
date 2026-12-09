<!--
  Top-of-window banner while a server can't be reached (user item c): what's down, when
  core retries, how many messages wait in the outbox, and "Retry now". Slides away when
  the server is back (AppState toasts "Back online").
-->
<script lang="ts">
  import { slide } from "svelte/transition";
  import { useApp } from "../lib/state/context";
  import { errInfo } from "../lib/errors";

  const app = useApp();
  const down = $derived(app.offlineServers);
  const hosts = $derived(down.map(hostOf));

  let now = $state(Date.now());
  let lastRefresh = 0;
  $effect(() => {
    if (down.length === 0) return;
    const t = setInterval(() => {
      now = Date.now();
      // The countdown ran out and we're still offline: ask core for the next probe time.
      if (nextRetry !== null && now > nextRetry + 1500 && now - lastRefresh > 3000) {
        lastRefresh = now;
        void app.refreshConnectivity();
      }
    }, 1000);
    return () => clearInterval(t);
  });

  const nextRetry = $derived(
    down
      .map((u) => app.serverStatus[u]?.next_retry_ms ?? null)
      .filter((x): x is number => x !== null)
      .sort((a, b) => a - b)[0] ?? null,
  );
  const retryIn = $derived(nextRetry === null ? null : Math.max(0, Math.ceil((nextRetry - now) / 1000)));
  const detail = $derived(app.lastNetworkError);
  const lanHint = $derived(!!detail && /local network/i.test(detail));
  let retrying = $state(false);

  function hostOf(url: string): string {
    try {
      return new URL(url).host;
    } catch {
      return url;
    }
  }

  async function retry() {
    retrying = true;
    await app.retryNow();
    retrying = false;
  }
</script>

{#if down.length > 0}
  <div class="offline" role="status" aria-live="polite" data-testid="offline-banner" transition:slide={{ duration: typeof document !== "undefined" && document.hidden ? 0 : 180 }} data-tauri-drag-region>
    <span class="dot" aria-hidden="true"></span>
    <span class="msg">
      <b>Offline:</b> can't reach {hosts.join(", ")}
      {#if retryIn !== null}<span class="sep">·</span><span data-testid="offline-retry-in">{retryIn > 0 ? `retrying in ${retryIn}s` : "retrying…"}</span>{:else}<span class="sep">·</span>retrying automatically{/if}
      {#if app.queued > 0}<span class="sep">·</span><span data-testid="offline-queued">{app.queued} {app.queued === 1 ? "message" : "messages"} queued</span>{/if}
      {#if lanHint}<span class="sep">·</span>macOS may be blocking local network access{/if}
    </span>
    {#if detail}
      <details class="detail">
        <summary>Details</summary>
        <code>{errInfo(detail).detail ?? detail}</code>
      </details>
    {/if}
    <button class="btn" onclick={retry} disabled={retrying} data-testid="offline-retry">{retrying ? "Retrying…" : "Retry now"}</button>
  </div>
{/if}

<style>
  .offline {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 14px;
    background: var(--warn-soft, rgba(229, 168, 75, 0.16));
    border-bottom: 1px solid var(--warn, #e5a84b);
    color: var(--fg-strong);
    font-size: 12.5px;
    flex-wrap: wrap;
  }
  :global(:root.tauri) .offline {
    padding-left: 84px; /* clear the traffic lights */
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--warn, #e5a84b);
    animation: pulse 1.6s ease-in-out infinite;
    flex: none;
  }
  .msg {
    flex: 1;
    min-width: 0;
  }
  .sep {
    margin: 0 6px;
    opacity: 0.5;
  }
  .detail {
    font-size: 11.5px;
    color: var(--fg-dim);
    max-width: 40%;
  }
  .detail summary {
    cursor: pointer;
  }
  .detail code {
    display: block;
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
  }
  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .dot {
      animation: none;
    }
  }
</style>
