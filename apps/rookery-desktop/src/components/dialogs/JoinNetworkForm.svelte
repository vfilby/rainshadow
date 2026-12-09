<!--
  Join a network with an invite link (GUI.md §4.5). The paste field is tolerant: whitespace
  and box-drawing characters from a terminal copy are stripped (clean_link; the bridge
  cleans again in Rust). After submit it shows the inviter fingerprint from the link and
  waits for `network_joined`.
-->
<script lang="ts">
  import { cleanLink, inviteFingerprint, inviteServer } from "../../lib/format";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";

  let { initialLink = "", initialNick = "" }: { initialLink?: string; initialNick?: string } = $props();
  const app = useApp();

  // svelte-ignore state_referenced_locally
  let link = $state(initialLink);
  // svelte-ignore state_referenced_locally
  let nick = $state(initialNick || app.networks[0]?.my_nick || "");
  let error = $state<string | null>(null);
  let busy = $state(false);
  let waiting = $state(false);

  const clean = $derived(cleanLink(link));
  const fp = $derived(link.includes("rookery://") ? inviteFingerprint(link) : null);
  const host = $derived(link.includes("rookery://") ? inviteServer(link) : null);
  const pendingId = $derived(waiting ? app.pending.find((p) => p.nick === nick.trim())?.id ?? null : null);

  async function join(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    if (!clean.startsWith("rookery://")) return (error = "paste the rookery:// invite link you were sent");
    if (!nick.trim()) return (error = "pick a nick");
    busy = true;
    try {
      await app.backend.joinNetwork(clean, nick.trim());
      app.awaitingJoin = true;
      waiting = true;
      await app.refreshPending();
    } catch (err) {
      error = errText(err);
    } finally {
      busy = false;
    }
  }

  async function cancel() {
    if (pendingId) {
      try {
        await app.backend.cancelJoin(pendingId);
      } catch (e) {
        app.toast(errText(e));
      }
      await app.refreshPending();
    }
    app.awaitingJoin = false;
    waiting = false;
  }
</script>

{#if waiting}
  <div class="waiting" data-testid="join-waiting" role="status">
    <div class="spinner" aria-hidden="true"></div>
    <p><b>Join request left in the drop.</b> Waiting for the inviter's rookery to admit you…</p>
    {#if fp}
      <p class="dim">The inviter's fingerprint from the link:</p>
      <p class="fp mono" data-testid="join-fp">{fp}</p>
      <p class="dim small">They can confirm it on their side (it's shown in their invite dialog).</p>
    {/if}
    <p class="dim small">You can close this; it keeps waiting in the background.</p>
    {#if pendingId}
      <button class="btn" onclick={cancel}>Cancel join</button>
    {/if}
  </div>
{:else}
  <form onsubmit={join} data-testid="join-network-form">
    <label class="field">
      <span>Invite link</span>
      <textarea
        class="input mono link"
        rows="3"
        bind:value={link}
        placeholder="rookery://…/join?…  (paste it whole; wrapped copies are fine)"
        spellcheck="false"
        data-testid="join-link"
      ></textarea>
      {#if host}
        <small>server <b>{host}</b>{#if fp} · inviter <span class="mono">{fp}</span>{/if}</small>
      {/if}
    </label>
    <label class="field">
      <span>Your nick</span>
      <input class="input" bind:value={nick} placeholder="muninn" autocomplete="off" data-testid="join-nick" />
    </label>
    {#if error}<p class="error-text" role="alert" data-testid="join-error">{error}</p>{/if}
    <div class="submit">
      <button class="btn primary" type="submit" disabled={busy} data-testid="join-submit">{busy ? "Joining…" : "Join network"}</button>
    </div>
  </form>
{/if}

<style>
  .link {
    font-size: 11.5px;
    word-break: break-all;
  }
  .submit {
    display: flex;
    justify-content: flex-end;
    margin-top: 4px;
  }
  .waiting {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    padding: 8px 0 12px;
  }
  .waiting p {
    margin: 4px 0;
  }
  .fp {
    font-size: 13px;
    letter-spacing: 0.02em;
  }
  .small {
    font-size: 11.5px;
  }
  .spinner {
    width: 22px;
    height: 22px;
    margin-bottom: 10px;
    border-radius: 50%;
    border: 3px solid var(--border-strong);
    border-top-color: var(--accent);
    animation: spin 0.9s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
