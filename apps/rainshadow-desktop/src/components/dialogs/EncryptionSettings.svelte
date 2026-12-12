<!--
  Settings → Encryption (SPEC §9.1): encrypt the data dir with a passcode, change it, turn
  Touch ID unlock on or off, or decrypt. Passcodes go to the backend and are never kept here
  after the call. Real password fields (autocomplete new-password / current-password).
-->
<script lang="ts">
  import { backupsAndSnapshots, here } from "../../lib/platform";
  import { onMount } from "svelte";
  import type { EncryptionDto } from "../../lib/api";
  import { errInfo } from "../../lib/errors";
  import { useApp } from "../../lib/state/context";

  const app = useApp();
  let status = $state<EncryptionDto | null>(null);
  let mode = $state<"idle" | "enable" | "change" | "disable">("idle");
  let current = $state("");
  let next = $state("");
  let again = $state("");
  let busy = $state(false);
  let error = $state<string | null>(null);

  onMount(async () => {
    try {
      status = await app.backend.encryptionStatus();
    } catch (e) {
      error = errInfo(e).text;
    }
  });

  function open(m: typeof mode) {
    mode = m;
    current = next = again = "";
    error = null;
  }

  const min = $derived(status?.min_passcode_len ?? 8);
  const newOk = $derived([...next].length >= min && next === again);

  async function run(e: Event) {
    e.preventDefault();
    if (busy) return;
    if ((mode === "enable" || mode === "change") && next !== again) {
      error = "The new passcodes don't match.";
      return;
    }
    busy = true;
    error = null;
    try {
      if (mode === "enable") status = await app.backend.enableEncryption(next);
      else if (mode === "change") status = await app.backend.changePasscode(current, next);
      else if (mode === "disable") status = await app.backend.disableEncryption(current);
      app.toast(
        mode === "enable" ? "data encrypted" : mode === "change" ? "passcode changed" : "data decrypted: files are plaintext again",
      );
      open("idle");
    } catch (err) {
      error = errInfo(err).text;
    } finally {
      busy = false;
      current = "";
    }
  }

  async function touchId(on: boolean) {
    busy = true;
    error = null;
    try {
      status = await app.backend.setTouchId(on);
    } catch (err) {
      error = errInfo(err).text;
    } finally {
      busy = false;
    }
  }
</script>

<section data-testid="encryption-settings">
  <h3>Encryption on {here()}</h3>
  {#if !status}
    <p class="dim">…</p>
  {:else if mode === "idle"}
    {#if status.encrypted}
      <p data-testid="encryption-state">
        <b>Encrypted.</b> Messages, keys and server tokens in the data directory are encrypted with a key that only
        your passcode{status.touch_id ? " or Touch ID" : ""} unlocks. rainshadow asks for it at every start.
      </p>
      <div class="row">
        <button class="btn" onclick={() => open("change")} data-testid="change-passcode">Change passcode…</button>
        <button class="btn ghost" onclick={() => open("disable")} data-testid="disable-encryption">Decrypt…</button>
      </div>
      <label class="check">
        <input
          type="checkbox"
          checked={status.touch_id}
          disabled={busy || (!status.touch_id_available && !status.touch_id)}
          onchange={(e) => touchId(e.currentTarget.checked)}
          data-testid="touch-id"
        />
        Unlock with Touch ID (the passcode always works too)
      </label>
      {#if !status.touch_id_available && status.touch_id_unavailable_reason}
        <small class="note" data-testid="touch-id-unavailable">{status.touch_id_unavailable_reason}</small>
      {/if}
    {:else}
      <p data-testid="encryption-state">
        <b>Not encrypted.</b> The data directory is readable by your user account only, but anyone with your disk or
        a backup can read your messages and keys. Encrypt it with a passcode you'll enter at every start.
      </p>
      <button class="btn" onclick={() => open("enable")} data-testid="enable-encryption">Encrypt with a passcode…</button>
    {/if}
  {:else}
    <form onsubmit={run} autocomplete="on">
      <input class="hidden" type="text" name="username" autocomplete="username" value="rainshadow ({app.dataDir})" readonly tabindex="-1" aria-hidden="true" />
      {#if mode === "change" || mode === "disable"}
        <label class="field">
          <span>Current passcode</span>
          <input class="input" type="password" name="current-password" autocomplete="current-password" bind:value={current} data-testid="passcode-current" />
        </label>
      {/if}
      {#if mode === "enable" || mode === "change"}
        <label class="field">
          <span>New passcode <small class="dim">(at least {min} characters)</small></span>
          <input class="input" type="password" name="new-password" autocomplete="new-password" bind:value={next} data-testid="passcode-new" />
        </label>
        <label class="field">
          <span>New passcode again</span>
          <input class="input" type="password" name="new-password-again" autocomplete="new-password" bind:value={again} data-testid="passcode-again" />
        </label>
      {/if}
      <small class="note">
        {#if mode === "disable"}
          Every file goes back to plaintext (readable by anyone with your disk or a backup), and Touch ID unlock is removed.
        {:else}
          There is no way to recover your data without the passcode{mode === "change" ? "" : ": keep it in a password manager"}.
          {#if mode === "enable"}Copies of the old plaintext files can survive in {backupsAndSnapshots()} made before now.{/if}
        {/if}
      </small>
      {#if error}<p class="error-text" role="alert" data-testid="encryption-error">{error}</p>{/if}
      <div class="row">
        <button
          class="btn primary"
          type="submit"
          disabled={busy || (mode !== "enable" && !current) || (mode !== "disable" && !newOk)}
          data-testid="encryption-submit"
        >
          {busy ? "Working…" : mode === "enable" ? "Encrypt" : mode === "change" ? "Change passcode" : "Decrypt"}
        </button>
        <button class="btn ghost" type="button" onclick={() => open("idle")} disabled={busy}>Cancel</button>
      </div>
    </form>
  {/if}
  {#if mode === "idle" && error}<p class="error-text" role="alert" data-testid="encryption-error">{error}</p>{/if}
</section>

<style>
  section {
    padding: 4px 0 14px;
    border-bottom: 1px solid var(--border);
    margin-bottom: 12px;
  }
  h3 {
    margin: 0 0 10px;
    font-size: 12px;
    letter-spacing: var(--tracking-label);
    color: var(--fg-muted);
  }
  p {
    margin: 0 0 10px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 10px;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-bottom: 8px;
  }
  .note {
    display: block;
    margin-top: 6px;
    color: var(--fg-muted);
  }
  .hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    opacity: 0;
    pointer-events: none;
  }
</style>
