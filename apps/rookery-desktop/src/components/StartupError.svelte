<!--
  Blocking screen when core couldn't open the data dir (C5: another rookery client, e.g.
  the TUI, has it open). The message is display-ready; Retry calls retry_startup.
-->
<script lang="ts">
  import { useApp } from "../lib/state/context";
  import Raven from "./Raven.svelte";

  let { message, fatal = false }: { message: string; fatal?: boolean } = $props();
  const app = useApp();
</script>

<div class="blocked" role="alertdialog" tabindex="-1" aria-labelledby="startup-title" aria-describedby="startup-msg" data-testid="startup-error" data-tauri-drag-region>
  <Raven size={120} />
  <h1 id="startup-title">{fatal ? "rookery couldn't start" : "rookery is already open elsewhere"}</h1>
  <p id="startup-msg" class="msg">{message}</p>
  {#if !fatal}
    <p class="dim">Only one rookery client can use a data directory at a time, so the TUI and this app never write over each other. Quit the other one, then retry.</p>
  {/if}
  <button class="btn primary big" onclick={() => (fatal ? app.init() : app.retry())} disabled={app.retrying} data-testid="retry-startup">
    {app.retrying ? "Retrying…" : "Retry"}
  </button>
</div>

<style>
  .blocked {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 32px;
    text-align: center;
  }
  h1 {
    margin: 18px 0 4px;
    font-size: 18px;
    font-weight: 650;
  }
  .msg {
    max-width: 560px;
    padding: 10px 14px;
    border-radius: var(--radius);
    background: var(--bg-sunk);
    font-family: var(--font-mono);
    font-size: 12px;
    word-break: break-word;
  }
  p {
    max-width: 520px;
    margin: 4px 0 12px;
  }
</style>
