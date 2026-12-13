<!--
  Settings → Recovery (SPEC §3.3): whether this account has a recovery key, which networks
  it protects, whether removing a device asks for it, and the actions: set it up (shows the
  key once), change gating (needs the key where bindings exist), replace the key (needs the
  old one), forget the key held in memory. Keys typed here go to the backend and are never
  kept after the call.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import type { RecoveryStatusDto } from "../../lib/api";
  import { errInfo } from "../../lib/errors";
  import { errKind } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";

  const app = useApp();
  let status = $state<RecoveryStatusDto | null>(null);
  let mode = $state<"idle" | "gating" | "rotate">("idle");
  /** The gating value being switched to (asked for the key first). */
  let gatingTo = $state(true);
  let key = $state("");
  let busy = $state(false);
  let error = $state<string | null>(null);

  async function refresh() {
    try {
      status = await app.backend.recoveryStatus();
    } catch (e) {
      error = errInfo(e).text;
    }
  }

  onMount(() => {
    void refresh();
    const t = setInterval(() => void refresh(), 5000);
    return () => clearInterval(t);
  });

  function open(m: typeof mode) {
    mode = m;
    key = "";
    error = null;
  }

  async function setup() {
    busy = true;
    error = null;
    try {
      const k = await app.backend.recoverySetup();
      app.shell.echo("Recovery key made", "/recovery setup");
      app.open({ kind: "recovery_key", value: k });
    } catch (e) {
      error = errInfo(e).text;
    } finally {
      busy = false;
    }
  }

  /** Toggle gating; where bindings exist the backend wants the key, so ask for it then. */
  async function gating(on: boolean, typed: string | null) {
    busy = true;
    error = null;
    try {
      await app.backend.setRecoveryGating(on, typed);
      app.shell.echo(on ? "Removing a device now takes your recovery key" : "Devices can remove each other again", `/recovery gating ${on ? "on" : "off"}`);
      open("idle");
      await refresh();
    } catch (e) {
      if (errKind(e) === "recovery_key_required" && typed === null) {
        gatingTo = on;
        open("gating");
      } else {
        error = errInfo(e).text;
      }
    } finally {
      busy = false;
    }
  }

  async function rotate(e: SubmitEvent) {
    e.preventDefault();
    if (busy || !key.trim()) return;
    busy = true;
    error = null;
    try {
      const k = await app.backend.recoveryRotate(key.trim());
      open("idle");
      await refresh();
      app.open({ kind: "recovery_key", value: k, flag: true });
    } catch (err) {
      error = errInfo(err).text;
    } finally {
      busy = false;
      key = "";
    }
  }

  async function submitGating(e: SubmitEvent) {
    e.preventDefault();
    if (busy || !key.trim()) return;
    await gating(gatingTo, key.trim());
    key = "";
  }

  async function forget() {
    try {
      await app.backend.forgetRecoveryKey();
      await refresh();
    } catch (e) {
      error = errInfo(e).text;
    }
  }
</script>

<section data-testid="recovery-settings">
  <h3>Recovery</h3>
  {#if !status}
    <p class="dim">…</p>
  {:else if mode === "idle"}
    {#if status.set_up}
      <p data-testid="recovery-state">
        <b>Recovery key set up{status.set_up_ms ? ` on ${new Date(status.set_up_ms).toLocaleDateString()}` : ""}.</b>
        If every device is lost, it brings your identity back with a recovery link from anyone on a network. If one is
        stolen, it is what lets the rest of your devices remove it without being removed first.
      </p>
      {#if status.networks.length > 0}
        <ul class="nets" data-testid="recovery-networks">
          {#each status.networks as n (n.network)}
            <li>
              <span class="name">{n.name}</span>
              <span class="st" class:ok={n.bound} class:wait={!n.bound}>
                {#if n.bound}
                  protected{n.gating ? ", removing a device takes the key" : ""}
                {:else if n.waiting_on.length > 0}
                  not yet: {n.waiting_on.join(", ")} {n.waiting_on.length === 1 ? "runs" : "run"} an older rainshadow
                {:else}
                  binding shortly
                {/if}
              </span>
            </li>
          {/each}
        </ul>
      {/if}
      <label class="check">
        <input type="checkbox" checked={status.gating} disabled={busy} onchange={(e) => gating(e.currentTarget.checked, null)} data-testid="recovery-gating" />
        Removing one of my devices asks for the recovery key
      </label>
      <small class="note">Off: any of your devices can remove another, so a stolen unlocked device can lock you out. Recovering always turns it back on.</small>
      <div class="row">
        <button class="btn ghost" onclick={() => open("rotate")} data-testid="recovery-rotate">Replace the key…</button>
        {#if status.key_cached}
          <button class="btn ghost" onclick={forget} data-testid="recovery-forget">Forget the key held in memory</button>
        {/if}
      </div>
    {:else}
      <p data-testid="recovery-state">
        <b>No recovery key yet.</b> Without one, a lost or stolen device is handled only by your other devices, and losing
        them all loses the identity. The key is 32 characters shown once; you write it down.
      </p>
      <button class="btn" onclick={setup} disabled={busy} data-testid="recovery-setup">{busy ? "Making…" : "Set up a recovery key…"}</button>
    {/if}
  {:else if mode === "gating"}
    <form onsubmit={submitGating}>
      <p>Turning that {gatingTo ? "on" : "off"} where your identity is already bound re-signs the bindings, which takes your recovery key.</p>
      <label class="field">
        <span>Recovery key</span>
        <input class="input mono" type="password" autocomplete="off" spellcheck="false" bind:value={key} placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX" data-testid="recovery-key-field" />
      </label>
      {#if error}<p class="error-text" role="alert" data-testid="recovery-error">{error}</p>{/if}
      <div class="row">
        <button class="btn primary" type="submit" disabled={busy || !key.trim()} data-testid="recovery-submit">{busy ? "Working…" : gatingTo ? "Turn on" : "Turn off"}</button>
        <button class="btn ghost" type="button" onclick={() => open("idle")} disabled={busy}>Cancel</button>
      </div>
    </form>
  {:else}
    <form onsubmit={rotate}>
      <p>A new key replaces the old one on every network where your identity is bound. The old key is needed once more.</p>
      <label class="field">
        <span>Current recovery key</span>
        <input class="input mono" type="password" autocomplete="off" spellcheck="false" bind:value={key} placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX" data-testid="recovery-key-field" />
      </label>
      {#if error}<p class="error-text" role="alert" data-testid="recovery-error">{error}</p>{/if}
      <div class="row">
        <button class="btn primary" type="submit" disabled={busy || !key.trim()} data-testid="recovery-submit">{busy ? "Working…" : "Replace the key"}</button>
        <button class="btn ghost" type="button" onclick={() => open("idle")} disabled={busy}>Cancel</button>
      </div>
    </form>
  {/if}
  {#if mode === "idle" && error}<p class="error-text" role="alert" data-testid="recovery-error">{error}</p>{/if}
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
  .nets {
    list-style: none;
    margin: 0 0 10px;
    padding: 0;
  }
  .nets li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 3px 0;
  }
  .st.ok {
    color: var(--sage, var(--fg-muted));
  }
  .st.wait {
    color: var(--fg-muted);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
    flex-wrap: wrap;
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
</style>
