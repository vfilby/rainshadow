<!--
  Dev-only control (MockBackend in `pnpm dev`): simulate the server going away and coming
  back, to work on the offline banner and queued sends. Never rendered in the app.
-->
<script lang="ts">
  import type { MockBackend } from "../lib/api";
  import { useApp } from "../lib/state/context";

  const app = useApp();
  const mock = app.backend as unknown as MockBackend;
  const offline = $derived(app.offlineServers.length > 0);
</script>

<div class="dev" data-testid="dev-offline">
  <span class="tag">mock</span>
  <button class="btn" onclick={() => mock.setReachable(offline)} data-testid="dev-toggle-offline">
    {offline ? "Bring server back" : "Simulate offline"}
  </button>
  <label title="Retry now succeeds">
    <input type="checkbox" bind:checked={mock.reachableOnRetry} /> retry works
  </label>
</div>

<style>
  .dev {
    position: fixed;
    right: 10px;
    bottom: 72px;
    z-index: 70;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 8px;
    border: 1px dashed var(--border-strong);
    border-radius: 8px;
    background: var(--bg-panel, var(--bg));
    font-size: 11px;
    color: var(--fg-dim);
    opacity: 0.6;
  }
  .dev:hover {
    opacity: 1;
  }
  .tag {
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }
  .btn {
    font-size: 11px;
    padding: 2px 8px;
  }
</style>
