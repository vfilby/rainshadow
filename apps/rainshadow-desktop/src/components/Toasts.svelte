<!-- Short notices. An echo toast (keys P6) also says which command the action equals:
     "✓ Filed #shallows under projects · same as typing `/group projects`". -->
<script lang="ts">
  import { useApp } from "../lib/state/context";
  import Icon from "./Icon.svelte";
  const app = useApp();
</script>

<div class="toasts" aria-live="polite" role="status">
  {#each app.toasts as t (t.id)}
    <div class="toast" class:echo={!!t.command} data-testid="toast">
      {#if t.command}<Icon name="check" size={14} />{/if}
      <span>{t.text}{#if (t.count ?? 1) > 1}<span class="n"> ×{t.count}</span>{/if}</span>
      {#if t.command}<span class="same" data-testid="toast-command">· same as typing <code>{t.command}</code></span>{/if}
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    z-index: 80;
    left: 50%;
    bottom: 84px;
    transform: translateX(-50%);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    pointer-events: none;
    max-width: calc(100vw - 32px);
  }
  .toast {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 7px 14px;
    border-radius: var(--radius-lg);
    background: var(--fg-strong);
    color: var(--bg);
    font-size: var(--text-md);
    font-weight: 500;
    box-shadow: var(--elev-2);
    animation: rise-in var(--dur-base) var(--ease-settle);
  }
  /* The toast inverts the theme, so its sage is the other theme's. */
  .toast.echo :global(.icon) {
    color: #376742;
  }
  :global(:root[data-theme="light"]) .toast.echo :global(.icon) {
    color: #9ecba6;
  }
  @media (prefers-color-scheme: light) {
    :global(:root:not([data-theme="dark"])) .toast.echo :global(.icon) {
      color: #9ecba6;
    }
  }
  .same {
    font-weight: 400;
    opacity: 0.75;
  }
  .same code {
    background: color-mix(in srgb, var(--bg) 18%, transparent);
    color: inherit;
  }
  .n {
    opacity: 0.7;
    font-variant-numeric: tabular-nums;
  }
</style>
