<!--
  The horizon (identity P5): the mark's ridge at the foot of the sidebar, as the connection
  indicator. A moon while every server answers ("clear · 2 networks"); a cloud and rain over
  the windward slope while one is out of reach ("rain over jpod · 1 waiting"). Collapses to
  a 32px footer with just the weather icon when the sidebar is short. No live region here: the
  App's announcer says what changed, once.
-->
<script lang="ts">
  import { here, keys } from "../lib/platform";
  import { horizonText } from "../lib/state/shell";
  import { useApp } from "../lib/state/context";
  import Icon from "./Icon.svelte";

  const app = useApp();
  const down = $derived(app.offlineServers);
  const downNames = $derived([...new Set(down.flatMap((u) => app.shell.networksOn(u)))]);
  const text = $derived(
    horizonText({
      networks: app.networks.length,
      down: downNames.length ? downNames : down.map((u) => u.replace(/^\w+:\/\//, "")),
      queued: app.queued,
    }),
  );
  const rain = $derived(down.length > 0);
</script>

<div class="horizon" class:rain data-testid="horizon">
  <svg class="land" viewBox="0 0 232 84" preserveAspectRatio="none" aria-hidden="true">
    <circle class="glow" cx="178" cy="13" r="10" />
    <circle class="moon" cx="178" cy="13" r="5" />
    <path class="cloud" d="M12 14c0-4 4-6 8-5 2-4 8-5 11-2 3-3 9-2 10 2 4-1 6 2 5 5z" />
    <path class="rainl" d="M17 19l-1.5 4M23 19l-1.5 4M29 19l-1.5 4M35 19l-1.5 4M20 26l-1 3M26 26l-1 3M32 26l-1 3" />
    <path class="ridge" d="M-2 44 L22 34 L36 38 L58 26 L68 30 L88 8 L106 26 L116 22 L140 34 L152 31 L174 38 L198 33 L234 42 L234 86 L-2 86 Z" />
  </svg>
  <div class="foot">
    <span
      class="st"
      title={rain ? `can't reach ${down.join(", ")}; messages wait on ${here()}` : "every server answers"}
      data-testid={rain ? "offline" : "online"}
    >
      <Icon name={rain ? "rain" : "moon"} size={14} />
      <span class="txt">{text}</span>
    </span>
    <button class="icon-btn" aria-label="Add a network" title="Create or join a network" onclick={() => app.open({ kind: "create_network" })} data-testid="add-network">
      <Icon name="plus" />
    </button>
    <button class="icon-btn" aria-label="Settings" title="Settings ({keys('⌘,')})" onclick={() => app.open({ kind: "settings" })} data-testid="open-settings">
      <Icon name="tune" />
    </button>
  </div>
</div>

<style>
  .horizon {
    --horizon-ridge: #090b13;
    --horizon-rim: rgba(163, 172, 214, 0.45);
    position: relative;
    height: 84px;
    flex: none;
    overflow: hidden;
  }
  :global(:root[data-theme="light"]) .horizon {
    --horizon-ridge: #e2d9c4;
    --horizon-rim: #c4b99d;
  }
  @media (prefers-color-scheme: light) {
    :global(:root:not([data-theme="dark"])) .horizon {
      --horizon-ridge: #e2d9c4;
      --horizon-rim: #c4b99d;
    }
  }
  .land {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .ridge {
    fill: var(--horizon-ridge);
    stroke: var(--horizon-rim);
    stroke-width: 1.25;
    stroke-linejoin: miter;
  }
  .moon {
    fill: var(--moon);
    transition: opacity var(--dur-clear) var(--ease-drift);
  }
  .glow {
    fill: var(--moon);
    opacity: 0.08;
  }
  .cloud {
    fill: var(--cloud);
    opacity: 0;
    transform: translateX(-12px);
    transition:
      opacity var(--dur-clear) var(--ease-drift),
      transform var(--dur-clear) var(--ease-drift);
  }
  .rainl {
    stroke: var(--rain);
    stroke-width: 1.5;
    stroke-linecap: round;
    opacity: 0;
    transition: opacity var(--dur-clear) var(--ease-drift);
  }
  .rain .cloud {
    opacity: 0.9;
    transform: none;
  }
  .rain .rainl {
    opacity: 0.9;
  }
  .rain .moon {
    opacity: 0.35;
  }
  :global(:root[data-theme="light"]) .moon {
    fill: #f3d9a9;
  }
  :global(:root[data-theme="light"]) .cloud {
    fill: #b7bed8;
  }
  .foot {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 2px;
    height: 32px;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 0 6px 0 12px;
    font-size: var(--text-sm);
    color: var(--fg-dim);
  }
  .st {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--fg-dim);
  }
  .st :global(.icon) {
    color: var(--sage);
  }
  .rain .st :global(.icon) {
    color: var(--rain);
  }
  .txt {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .icon-btn {
    color: var(--fg-muted);
  }

  /* A short sidebar keeps the 32px footer only (identity risk 5). */
  @container sidebar (max-height: 560px) {
    .horizon {
      height: 34px;
      border-top: 1px solid var(--border);
    }
    .land {
      display: none;
    }
  }
</style>
