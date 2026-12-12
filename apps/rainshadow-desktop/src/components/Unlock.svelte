<!--
  Unlock screen (SPEC §9.1): the data dir is encrypted, so nothing starts until the
  passcode (or Touch ID) unlocks it. A real form with a username + password pair so
  password managers can fill it. No recovery if the passcode is lost.
-->
<script lang="ts">
  import { Here } from "../lib/platform";
  import { onMount } from "svelte";
  import { useApp } from "../lib/state/context";
  import Mountains from "./Mountains.svelte";

  const app = useApp();
  let passcode = $state("");
  let error = $state<string | null>(null);
  let input = $state<HTMLInputElement>();

  async function submit(e: Event) {
    e.preventDefault();
    if (!passcode || app.unlocking) return;
    error = await app.unlock(passcode);
    if (error) {
      passcode = "";
      input?.focus();
    }
  }

  async function touchId() {
    error = await app.unlock(null);
  }

  onMount(() => {
    input?.focus();
  });
</script>

<main class="unlock" data-testid="unlock" data-tauri-drag-region>
  <div class="brand">
    <Mountains size={44} />
    <span>rainshadow</span>
  </div>
  <form class="card" onsubmit={submit} autocomplete="on" aria-labelledby="unlock-title">
    <h1 id="unlock-title" class="display">Welcome back.</h1>
    <p class="lead">{Here()}'s copy of your messages and keys is locked. Your passcode opens it.</p>
    <!-- For password managers: which "account" this passcode belongs to. -->
    <input class="hidden" type="text" name="username" autocomplete="username" value="rainshadow ({app.dataDir})" readonly tabindex="-1" aria-hidden="true" />
    <label for="unlock-passcode" class="lbl">Passcode</label>
    <input
      id="unlock-passcode"
      class="input"
      type="password"
      name="password"
      autocomplete="current-password"
      bind:value={passcode}
      bind:this={input}
      disabled={app.unlocking}
      aria-invalid={!!error}
      aria-describedby={error ? "unlock-error" : "unlock-help"}
      data-testid="unlock-passcode"
    />
    {#if error}
      <p class="error-text" role="alert" id="unlock-error" data-testid="unlock-error">{error}</p>
    {:else}
      <p class="help" id="unlock-help">Nothing connects or checks for messages until it's open.</p>
    {/if}
    <button class="btn primary big" type="submit" disabled={!passcode || app.unlocking} data-testid="unlock-submit">
      {app.unlocking ? "Unlocking…" : "Unlock"}
    </button>
    {#if app.touchIdUnlock}
      <button class="btn big" type="button" onclick={touchId} disabled={app.unlocking} data-testid="unlock-touch-id">
        Unlock with Touch ID
      </button>
    {/if}
  </form>
  <p class="foot">
    <span class="mono">{app.dataDir}</span><br />A forgotten passcode can't be recovered: without it (or Touch ID) this copy is unreadable.
  </p>
</main>

<style>
  .unlock {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 22px;
    padding: calc(var(--titlebar-h) + 32px) 32px 32px;
    background: radial-gradient(ellipse at 50% 0%, var(--sky-top), transparent 60%), var(--bg);
  }
  :global(:root[data-theme="light"]) .unlock {
    background: radial-gradient(ellipse at 50% 0%, #fffaf0, transparent 60%), var(--bg);
  }
  @media (prefers-color-scheme: light) {
    :global(:root:not([data-theme="dark"])) .unlock {
      background: radial-gradient(ellipse at 50% 0%, #fffaf0, transparent 60%), var(--bg);
    }
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 12px;
    font-size: 18px;
    font-weight: 600;
    color: var(--fg-strong);
  }
  .card {
    width: 380px;
    max-width: 100%;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
    padding: 28px 30px 26px;
    border-radius: var(--radius-xl);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--shadow);
  }
  h1 {
    margin: 0;
    font-size: var(--text-display);
    line-height: 1.2;
    color: var(--fg-strong);
  }
  .lead {
    margin: 2px 0 12px;
    color: var(--fg-dim);
  }
  .lbl {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--fg-dim);
  }
  .input {
    height: 36px;
    font-size: 14px;
  }
  .help {
    margin: 0 0 6px;
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .error-text {
    margin: 0 0 6px;
  }
  .hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    opacity: 0;
    pointer-events: none;
  }
  .foot {
    max-width: 420px;
    margin: 0;
    text-align: center;
    color: var(--fg-muted);
    font-size: var(--text-sm);
    word-break: break-word;
  }
  .foot .mono {
    font-size: var(--text-xs);
  }
</style>
