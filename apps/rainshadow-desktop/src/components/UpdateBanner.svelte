<!--
  A newer release is out (src-tauri/src/update.rs). Lowers from the title bar like the weather
  banner, in accent colour: "rainshadow 0.2.18 is available · you have 0.2.12", Download (opens
  the release page) and Later (hides it until a newer release or the next launch). The
  weather banner, if any, comes first: being out of reach matters more.
-->
<script lang="ts">
  import { slide } from "svelte/transition";
  import { useApp } from "../lib/state/context";

  const app = useApp();
  const u = $derived(app.updateDismissed ? null : app.update);
</script>

{#if u}
  <div
    class="update"
    role="status"
    data-testid="update-banner"
    transition:slide={{ duration: typeof document !== "undefined" && document.hidden ? 0 : 280 }}
    data-tauri-drag-region
  >
    <span class="msg">
      <b>rainshadow {u.latest} is available</b>
      <span class="sep">·</span>
      you have {u.current}
    </span>
    <button class="btn" onclick={() => app.openUpdate()} data-testid="update-download">Download</button>
    <button class="btn ghost" onclick={() => (app.updateDismissed = true)} data-testid="update-later">Later</button>
  </div>
{/if}

<style>
  .update {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 38px;
    padding: 6px 14px;
    background: color-mix(in srgb, var(--accent) 12%, var(--bg));
    border-bottom: 1px solid color-mix(in srgb, var(--accent) 35%, transparent);
    color: var(--fg);
    font-size: var(--text-md);
  }
  :global(:root.tauri.mac) .update {
    padding-left: 84px; /* clear the traffic lights */
  }
  /* Under the weather banner the traffic lights are already cleared. */
  :global(.weather) + .update {
    padding-left: 14px;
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
  .sep {
    margin: 0 6px;
    color: var(--fg-faint);
  }
</style>
