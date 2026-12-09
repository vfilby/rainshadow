<!--
  Join a network with an invite link (GUI.md §4.5). The paste field is tolerant: whitespace
  and box-drawing characters from a terminal copy are stripped (clean_link; the bridge
  cleans again in Rust). After submit it shows the inviter fingerprint from the link and
  waits for `network_joined`.
-->
<script lang="ts">
  import { cleanLink, inviteFingerprint, inviteServer } from "../../lib/format";
  import { errDetail, errText } from "../../lib/state/app.svelte";
  import ErrorText from "../ErrorText.svelte";
  import { useApp } from "../../lib/state/context";

  let { initialLink = "", initialNick = "" }: { initialLink?: string; initialNick?: string } = $props();
  const app = useApp();

  // svelte-ignore state_referenced_locally
  let link = $state(initialLink);
  // svelte-ignore state_referenced_locally
  let nick = $state(initialNick || app.networks[0]?.my_nick || "");
  let error = $state<string | null>(null);
  let errorDetail = $state<string | null>(null);
  let busy = $state(false);
  let waiting = $state(false);
  let since = $state(0);
  let now = $state(Date.now());

  $effect(() => {
    if (!waiting) return;
    const t = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(t);
  });

  function elapsed(ms: number): string {
    const s = Math.max(0, Math.floor(ms / 1000));
    if (s < 60) return `${s}s`;
    const m = Math.floor(s / 60);
    return m < 60 ? `${m}m ${s % 60}s` : `${Math.floor(m / 60)}h ${m % 60}m`;
  }

  const clean = $derived(cleanLink(link));
  const fp = $derived(link.includes("rainshadow://") ? inviteFingerprint(link) : null);
  const host = $derived(link.includes("rainshadow://") ? inviteServer(link) : null);
  const pendingId = $derived(waiting ? app.pending.find((p) => p.nick === nick.trim())?.id ?? null : null);

  async function join(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    errorDetail = null;
    if (!clean.startsWith("rainshadow://")) return (error = "paste the rainshadow:// invite link you were sent");
    if (!nick.trim()) return (error = "pick a nick");
    busy = true;
    try {
      await app.backend.joinNetwork(clean, nick.trim());
      app.awaitingJoin = true;
      waiting = true;
      since = Date.now();
      now = since;
      await app.refreshPending();
    } catch (err) {
      error = errText(err);
      errorDetail = errDetail(err);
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
    <p><b>Join request left in the drop.</b> Waiting for the inviter's rainshadow to admit you…</p>
    <p class="elapsed mono" data-testid="join-elapsed">waiting {elapsed(now - since)}</p>
    <p class="dim small">
      The inviter's rainshadow app or TUI has to be <b>running</b> to let you in; there's no server
      that can do it for them. If they're offline, it happens as soon as they open rainshadow.
    </p>
    {#if fp}
      <p class="dim">The inviter's fingerprint from the link:</p>
      <p class="fp mono" data-testid="join-fp">{fp}</p>
      <p class="dim small">They can confirm it on their side (it's shown in their invite dialog).</p>
    {/if}
    <p class="dim small">
      You can close this window or quit rainshadow: the join resumes automatically the next time
      rainshadow runs, and the network appears in the sidebar when you're in.
    </p>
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
        placeholder="rainshadow://…/join?…  (paste it whole; wrapped copies are fine)"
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
    {#if error}<ErrorText text={error} detail={errorDetail} testid="join-error" />{/if}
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
  .elapsed {
    color: var(--fg-dim);
    font-size: 12px;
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
