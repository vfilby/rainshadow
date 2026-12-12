<!--
  Weather banner (REDESIGN §8; identity weather banner; calm P8). Short outages get no banner:
  the horizon rains, the network band shows a rain icon, queued lines say *queued*. After two
  minutes out of reach, or at once for failures that won't clear on their own, this lowers
  from the title bar in rain colour: "jpod is out of reach · trying again in 8 s · 2
  messages waiting", Try now. The countdown is not a live region (the App's announcer says
  offline / back / queued once).
-->
<script lang="ts">
  import { slide } from "svelte/transition";
  import { useApp } from "../lib/state/context";
  import { errInfo } from "../lib/errors";
  import { isMac } from "../lib/platform";
  import Icon from "./Icon.svelte";

  const app = useApp();
  const shell = app.shell;
  const down = $derived(shell.bannerServers);
  const hosts = $derived(down.map(hostOf));
  const names = $derived([...new Set(down.flatMap((u) => shell.networksOn(u)))]);

  let lastRefresh = 0;
  const nextRetry = $derived(
    down
      .map((u) => app.serverStatus[u]?.next_retry_ms ?? null)
      .filter((x): x is number => x !== null)
      .sort((a, b) => a - b)[0] ?? null,
  );
  const retryIn = $derived(nextRetry === null ? null : Math.max(0, Math.ceil((nextRetry - shell.now) / 1000)));
  $effect(() => {
    // The countdown ran out and we're still offline: ask core for the next probe time.
    const now = shell.now;
    if (down.length > 0 && nextRetry !== null && now > nextRetry + 1500 && now - lastRefresh > 3000) {
      lastRefresh = now;
      void app.refreshConnectivity();
    }
  });
  const detail = $derived(app.lastNetworkError);
  // Local Network privacy is a macOS thing; the core's message names it, the banner only on a Mac.
  const lanHint = $derived(isMac() && !!detail && /local network/i.test(detail));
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
  <div
    class="weather"
    data-testid="offline-banner"
    transition:slide={{ duration: typeof document !== "undefined" && document.hidden ? 0 : 280 }}
    data-tauri-drag-region
  >
    <Icon name="rain" size={16} />
    <span class="msg">
      <b>{names.length ? names.join(" and ") : hosts.join(", ")} {names.length > 1 || hosts.length > 1 ? "are" : "is"} out of reach</b>
      <span class="host">{hosts.join(", ")}</span>
      <span class="sep">·</span>
      <span data-testid="offline-retry-in">{retryIn === null ? "trying again on its own" : retryIn > 0 ? `trying again in ${retryIn} s` : "trying again…"}</span>
      {#if app.queued > 0}<span class="sep">·</span><span data-testid="offline-queued">{app.queued} {app.queued === 1 ? "message" : "messages"} waiting to go out</span>{/if}
      {#if lanHint}<span class="sep">·</span>macOS may be blocking local network access{/if}
    </span>
    {#if detail}
      <details class="detail">
        <summary>Details</summary>
        <code>{errInfo(detail).detail ?? detail}</code>
      </details>
    {/if}
    <button class="btn" onclick={retry} disabled={retrying} data-testid="offline-retry">{retrying ? "Trying…" : "Try now"}</button>
  </div>
{/if}

<style>
  .weather {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 38px;
    padding: 6px 14px;
    background: color-mix(in srgb, var(--rain) 14%, var(--bg));
    border-bottom: 1px solid color-mix(in srgb, var(--rain) 40%, transparent);
    color: var(--fg);
    font-size: var(--text-md);
    flex-wrap: wrap;
  }
  .weather > :global(.icon) {
    color: var(--rain);
  }
  :global(:root.tauri.mac) .weather {
    padding-left: 84px; /* clear the traffic lights */
  }
  .msg {
    flex: 1;
    min-width: 0;
    color: var(--fg-dim);
  }
  .msg b {
    color: var(--fg-strong);
    font-weight: 600;
  }
  .host {
    margin-left: 6px;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--fg-muted);
  }
  .sep {
    margin: 0 6px;
    color: var(--fg-faint);
  }
  .detail {
    font-size: var(--text-sm);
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
</style>
