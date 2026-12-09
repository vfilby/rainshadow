<!--
  Unlock screen (SPEC §9.1): the data dir is encrypted, so nothing starts until the
  passcode (or Touch ID) unlocks it. A real form with a username + password pair so
  password managers can fill it. No recovery if the passcode is lost.
-->
<script lang="ts">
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
  <Mountains size={120} />
  <h1>rainshadow is locked</h1>
  <p class="dim">Your messages and keys on this Mac are encrypted. Enter your passcode to open them.</p>
  <form class="card" onsubmit={submit} autocomplete="on">
    <!-- For password managers: which "account" this passcode belongs to. -->
    <input class="hidden" type="text" name="username" autocomplete="username" value="rainshadow ({app.dataDir})" readonly tabindex="-1" aria-hidden="true" />
    <label for="unlock-passcode" class="dim small">Passcode</label>
    <input
      id="unlock-passcode"
      class="input"
      type="password"
      name="password"
      autocomplete="current-password"
      bind:value={passcode}
      bind:this={input}
      disabled={app.unlocking}
      data-testid="unlock-passcode"
    />
    {#if error}<p class="error-text" role="alert" data-testid="unlock-error">{error}</p>{/if}
    <button class="btn primary big" type="submit" disabled={!passcode || app.unlocking} data-testid="unlock-submit">
      {app.unlocking ? "Unlocking…" : "Unlock"}
    </button>
    {#if app.touchIdUnlock}
      <button class="btn ghost" type="button" onclick={touchId} disabled={app.unlocking} data-testid="unlock-touch-id">
        Unlock with Touch ID
      </button>
    {/if}
  </form>
  <p class="foot dim small">{app.dataDir} · a forgotten passcode can't be recovered.</p>
</main>

<style>
  .unlock {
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
  p {
    max-width: 460px;
    margin: 4px 0 12px;
  }
  .card {
    width: 320px;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
    text-align: left;
  }
  .hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    opacity: 0;
    pointer-events: none;
  }
  .small {
    font-size: 12px;
  }
  .foot {
    margin-top: 18px;
    word-break: break-all;
  }
</style>
