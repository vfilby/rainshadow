<!--
  The recovery key, shown once (SPEC §3.3). `/recovery setup` (or Settings → Recovery) makes
  it and opens this sheet; `/recovery rotate` opens it with the new one. Nothing stores the
  key: the user writes it down (or copies it into a password manager) and closes the sheet.
  Closing is deliberate (a button), never Esc or the backdrop by accident.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { copySecret, SECRET_CLEAR_SECS } from "../../lib/api";
  import { keys } from "../../lib/platform";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import Icon from "../Icon.svelte";

  let { key, rotated = false }: { key: string; rotated?: boolean } = $props();
  const app = useApp();

  let copied = $state(false);
  let error = $state<string | null>(null);
  let confirm = $state(false);
  let field: HTMLTextAreaElement | undefined = $state();

  const groups = $derived(key.split("-"));

  onMount(() => {
    // Esc, the X and the backdrop ask first: the key is gone for good once this closes.
    app.closeGuard = () => {
      confirm = true;
      return false;
    };
    return () => {
      app.closeGuard = null;
    };
  });

  async function copyKey() {
    error = null;
    copied = await copySecret(app.backend, key);
    if (!copied) {
      field?.select();
      error = `Couldn't reach the clipboard; the key is selected, press ${keys("⌘C")}.`;
    }
  }

  function done() {
    app.closeGuard = null;
    app.close();
  }
</script>

<Dialog
  title={rotated ? "Your new recovery key" : "Your recovery key"}
  onclose={() => app.requestClose()}
  testid="recovery-key-dialog"
  width={620}
  command={rotated ? "/recovery rotate" : "/recovery setup"}
>
  {#if confirm}
    <div class="confirm" role="alertdialog" aria-labelledby="rk-confirm-title" data-testid="recovery-key-confirm">
      <h3 id="rk-confirm-title">Have you written it down?</h3>
      <p class="small">This is the only time the key is shown. Without it, a lost or stolen device can't be recovered from.</p>
      <div class="row">
        <button class="btn primary" onclick={() => (confirm = false)} data-testid="recovery-key-keep">Show it again</button>
        <button class="btn" onclick={done} data-testid="recovery-key-close-anyway">I have it, close</button>
      </div>
    </div>
  {/if}
  <p class="lead">
    Write these 32 characters down and keep them somewhere safe, or put them in a password manager that isn't only on this computer.
    They are shown <b>only now</b> and stored nowhere.
  </p>
  <div class="key" data-testid="recovery-key">
    {#each groups as g, i (i)}<span class="g mono">{g}</span>{/each}
  </div>
  <textarea class="hidden" readonly bind:this={field} value={key} aria-hidden="true" tabindex="-1"></textarea>
  <div class="row">
    <button class="btn copy" class:done={copied} onclick={copyKey} data-testid="copy-recovery-key">
      {#if copied}<Icon name="check" /> Copied{:else}<Icon name="link" /> Copy key{/if}
    </button>
    {#if copied && app.backend.kind === "tauri"}
      <span class="small ok"><Icon name="check" size={14} /> Hidden from clipboard history; cleared in {SECRET_CLEAR_SECS / 60} minutes.</span>
    {/if}
  </div>
  {#if error}<p class="error-text">{error}</p>{/if}
  <ul class="what small">
    <li>If every device is lost, this key and a recovery link from anyone on a network bring your identity back there: same nick, same channels.</li>
    <li>If a device is stolen, your other devices need this key before one of them can remove another, so the thief can't lock you out.</li>
    {#if rotated}
      <li>The old key stops working on each network as the new binding lands.</li>
    {:else}
      <li>Each network you're on is bound to it over the next minute; Settings → Recovery shows which.</li>
    {/if}
    <li>Typos are caught on entry; O, I and L are read as 0 and 1.</li>
  </ul>
  {#snippet actions()}
    <button class="btn primary" onclick={done} data-testid="recovery-key-done" data-autofocus>I wrote it down</button>
  {/snippet}
</Dialog>

<style>
  .lead {
    margin: 0 0 14px;
  }
  .key {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 8px 14px;
    padding: 16px 18px;
    border-radius: var(--radius);
    background: var(--bg-sunken, var(--bg-raised));
    border: 1px solid var(--border);
    user-select: all;
  }
  .g {
    font-size: 22px;
    letter-spacing: 0.08em;
    text-align: center;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 12px;
  }
  .what {
    margin: 14px 0 0;
    padding-left: 18px;
    color: var(--fg-muted);
  }
  .what li + li {
    margin-top: 4px;
  }
  .ok {
    color: var(--sage, var(--fg-muted));
  }
  .hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    opacity: 0;
    pointer-events: none;
  }
  .confirm {
    margin-bottom: 14px;
    padding: 12px 14px;
    border-radius: var(--radius);
    border: 1px solid var(--border);
    background: var(--bg-raised);
  }
  .confirm h3 {
    margin: 0 0 6px;
  }
</style>
