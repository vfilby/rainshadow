<!--
  Blocking screen when core couldn't open the data dir (C5: another rainshadow client, e.g.
  the TUI, has it open). The message is display-ready; Retry calls retry_startup.
-->
<script lang="ts">
  import { useApp } from "../lib/state/context";
  import Mountains from "./Mountains.svelte";

  let { message, fatal = false }: { message: string; fatal?: boolean } = $props();
  const app = useApp();

  let other = $state(false);
  let path = $state("~/rainshadow-gui");
  let otherError = $state<string | null>(null);

  async function useOther(e: Event) {
    e.preventDefault();
    otherError = await app.useDataDir(path);
  }
</script>

<div class="blocked" role="alertdialog" tabindex="-1" aria-labelledby="startup-title" aria-describedby="startup-msg" data-testid="startup-error" data-tauri-drag-region>
  <Mountains size={120} />
  <h1 id="startup-title">{fatal ? "rainshadow couldn't start" : "rainshadow is already open elsewhere"}</h1>
  <p id="startup-msg" class="msg">{message}</p>
  {#if !fatal}
    <p class="dim">
      Another rainshadow client, most likely the <b>rainshadow</b> TUI in a terminal, has this data
      directory open. Only one client can use a data directory at a time, so they never write
      over each other. Quit the other one and press Retry.
    </p>
  {/if}
  <button class="btn primary big" onclick={() => (fatal ? app.init() : app.retry())} disabled={app.retrying} data-testid="retry-startup">
    {app.retrying ? "Retrying…" : "Retry"}
  </button>
  {#if !fatal && !app.dataDirPinned}
    {#if !other}
      <button class="btn ghost" onclick={() => (other = true)} data-testid="other-data-dir">Use a different data dir…</button>
    {:else}
      <form class="other" onsubmit={useOther}>
        <p class="dim small">
          A different data dir is a separate rainshadow identity: you'll need to join your networks
          again from it. The choice is remembered.
        </p>
        <div class="row">
          <input class="input mono" bind:value={path} aria-label="Data directory path" data-testid="other-data-dir-path" />
          <button class="btn" type="submit" disabled={app.retrying}>Open</button>
        </div>
        {#if otherError}<p class="error-text" role="alert">{otherError}</p>{/if}
      </form>
    {/if}
  {/if}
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
  .other {
    max-width: 520px;
    margin-top: 10px;
  }
  .row {
    display: flex;
    gap: 8px;
  }
  .row .input {
    flex: 1;
  }
  .small {
    font-size: 12px;
  }
  p {
    max-width: 520px;
    margin: 4px 0 12px;
  }
</style>
