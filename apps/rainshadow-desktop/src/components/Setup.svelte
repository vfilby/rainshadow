<!--
  Setup screen (SPEC §9.1): a new data dir is encrypted by default, so before the core starts
  the user picks a passcode (and, where this build can, Touch ID). "Continue without
  encryption" is the explicit opt-out; it sticks because the core then writes its state and
  the dir isn't new any more. Shown once. A real form (username + new-password pair) so
  password managers offer to save the passcode.
-->
<script lang="ts">
  import { diskEncryption, here } from "../lib/platform";
  import { onMount } from "svelte";
  import { useApp } from "../lib/state/context";
  import Mountains from "./Mountains.svelte";

  const app = useApp();
  let passcode = $state("");
  let again = $state("");
  let touchId = $state(false);
  let error = $state<string | null>(null);
  let input = $state<HTMLInputElement>();

  const min = $derived(app.minPasscodeLen);
  const long = $derived([...passcode].length >= min);

  async function submit(e: Event) {
    e.preventDefault();
    if (app.settingUp) return;
    if (!long) {
      error = `The passcode needs at least ${min} characters.`;
      return;
    }
    if (passcode !== again) {
      error = "The passcodes don't match.";
      return;
    }
    error = await app.setUp(passcode, touchId && app.touchIdAvailable);
    if (error) input?.focus();
  }

  async function skip() {
    if (app.settingUp) return;
    error = await app.setUp(null);
  }

  onMount(() => {
    input?.focus();
  });
</script>

<main class="setup" data-testid="setup" data-tauri-drag-region>
  <div class="brand">
    <Mountains size={44} />
    <span>rainshadow</span>
  </div>
  <form class="card" onsubmit={submit} autocomplete="on" aria-labelledby="setup-title">
    <h1 id="setup-title" class="display">Choose a passcode.</h1>
    <p class="lead">Your messages, keys and files on {here()} are encrypted with it. rainshadow asks for it at every start.</p>
    <!-- For password managers: which "account" this passcode belongs to. -->
    <input class="hidden" type="text" name="username" autocomplete="username" value="rainshadow ({app.dataDir})" readonly tabindex="-1" aria-hidden="true" />
    <label for="setup-passcode" class="lbl">Passcode <span class="dim">(at least {min} characters)</span></label>
    <input
      id="setup-passcode"
      class="input"
      type="password"
      name="new-password"
      autocomplete="new-password"
      bind:value={passcode}
      bind:this={input}
      disabled={app.settingUp}
      aria-invalid={!!error}
      data-testid="setup-passcode"
    />
    <label for="setup-again" class="lbl">Passcode again</label>
    <input
      id="setup-again"
      class="input"
      type="password"
      name="new-password-again"
      autocomplete="new-password"
      bind:value={again}
      disabled={app.settingUp}
      aria-invalid={!!error}
      aria-describedby={error ? "setup-error" : "setup-help"}
      data-testid="setup-again"
    />
    {#if app.touchIdAvailable}
      <label class="check">
        <input type="checkbox" bind:checked={touchId} disabled={app.settingUp} data-testid="setup-touch-id" />
        Unlock with Touch ID too
      </label>
    {/if}
    {#if error}
      <p class="error-text" role="alert" id="setup-error" data-testid="setup-error">{error}</p>
    {:else}
      <p class="help" id="setup-help">A forgotten passcode can't be recovered: keep it in a password manager.</p>
    {/if}
    <button class="btn primary big" type="submit" disabled={!passcode || !again || app.settingUp} data-testid="setup-submit">
      {app.settingUp ? "Encrypting…" : "Encrypt and continue"}
    </button>
  </form>
  <div class="skip">
    <button class="btn ghost" type="button" onclick={skip} disabled={app.settingUp} data-testid="setup-skip">
      Continue without encryption
    </button>
    <p class="foot">
      Without it, anyone with access to this user account or its backups can read your history{diskEncryption() ? ` (${diskEncryption()} helps)` : ""}.
      You can turn it on later in Settings.
    </p>
  </div>
  <p class="foot mono">{app.dataDir}</p>
</main>

<style>
  .setup {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 22px;
    padding: calc(var(--titlebar-h) + 32px) 32px 32px;
    background: radial-gradient(ellipse at 50% 0%, var(--sky-top), transparent 60%), var(--bg);
    overflow-y: auto;
  }
  :global(:root[data-theme="light"]) .setup {
    background: radial-gradient(ellipse at 50% 0%, #fffaf0, transparent 60%), var(--bg);
  }
  @media (prefers-color-scheme: light) {
    :global(:root:not([data-theme="dark"])) .setup {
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
  .lbl .dim {
    font-weight: 400;
    color: var(--fg-muted);
  }
  .input {
    height: 36px;
    font-size: 14px;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 4px 0 2px;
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
  .skip {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
  }
  .foot {
    max-width: 420px;
    margin: 0;
    text-align: center;
    color: var(--fg-muted);
    font-size: var(--text-sm);
    word-break: break-word;
  }
  .foot.mono {
    font-size: var(--text-xs);
  }
</style>
