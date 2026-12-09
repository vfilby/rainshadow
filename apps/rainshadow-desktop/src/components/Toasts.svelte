<script lang="ts">
  import { useApp } from "../lib/state/context";
  const app = useApp();
</script>

<div class="toasts" aria-live="polite" role="status">
  {#each app.toasts as t (t.id)}
    <div class="toast" data-testid="toast">{t.text}{#if (t.count ?? 1) > 1}<span class="n"> ×{t.count}</span>{/if}</div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    z-index: 80;
    left: 50%;
    bottom: 76px;
    transform: translateX(-50%);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    pointer-events: none;
  }
  .toast {
    padding: 7px 14px;
    border-radius: 18px;
    background: var(--fg-strong);
    color: var(--bg);
    font-size: 12.5px;
    font-weight: 500;
    box-shadow: var(--shadow);
    animation: up 0.18s ease-out;
  }
  .n {
    opacity: 0.7;
    font-variant-numeric: tabular-nums;
  }
  @keyframes up {
    from {
      opacity: 0;
      transform: translateY(6px);
    }
  }
</style>
