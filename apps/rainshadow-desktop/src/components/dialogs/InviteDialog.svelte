<!--
  Invite (GUI.md §4.4): create_invite → big Copy button, the link in a selectable monospace
  field, my fingerprint, and (core C9) the list of my invites with revoke.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { copySecret, SECRET_CLEAR_SECS, type InviteDto } from "../../lib/api";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";

  let { network }: { network: string } = $props();
  const app = useApp();
  const net = $derived(app.net(network));

  let link = $state<string | null>(null);
  let error = $state<string | null>(null);
  let copied = $state(false);
  let invites = $state<InviteDto[]>([]);
  let field: HTMLTextAreaElement | undefined = $state();

  async function refreshInvites() {
    try {
      invites = await app.backend.invites(network);
    } catch {
      invites = [];
    }
  }

  async function mint() {
    error = null;
    copied = false;
    try {
      link = await app.backend.createInvite(network);
      await refreshInvites();
    } catch (e) {
      error = errText(e);
    }
  }

  onMount(() => {
    void mint();
  });

  async function copy() {
    if (!link) return;
    copied = await copySecret(app.backend, link);
    if (!copied) {
      field?.select();
      error = "couldn't reach the clipboard; the link is selected, press ⌘C";
    }
  }

  async function revoke(id: string) {
    try {
      await app.backend.revokeInvite(network, id);
      await refreshInvites();
    } catch (e) {
      app.toast(errText(e));
    }
  }
</script>

<Dialog title="Invite to {net?.name ?? 'network'}" onclose={() => app.close()} command="/network invite" testid="invite-dialog" width={520}>
  {#if error && !link}
    <p class="error-text" role="alert">{error}</p>
  {:else if !link}
    <p class="dim">making a single-use invite…</p>
  {:else}
    <button class="btn primary big copy" onclick={copy} data-testid="copy-invite">
      {copied ? "✓ Copied" : "Copy invite link"}
    </button>
    <label class="field">
      <span>Invite link</span>
      <textarea
        class="input mono link"
        readonly
        rows="3"
        value={link}
        bind:this={field}
        onfocus={(e) => (e.currentTarget as HTMLTextAreaElement).select()}
        data-testid="invite-link"
      ></textarea>
    </label>
    {#if error}<p class="error-text">{error}</p>{/if}
    <div class="fpbox">
      <div class="label">Your fingerprint in {net?.name}</div>
      <div class="fp mono" data-testid="invite-fp">{net?.my_fingerprint}</div>
      <div class="dim small">They should see this fingerprint when they join.</div>
    </div>
    <ul class="notes dim">
      <li>Single-use. Send it privately: anyone holding it can ask to join.</li>
      {#if app.backend.kind === "tauri"}<li>The copy is hidden from clipboard managers and cleared from the clipboard after {SECRET_CLEAR_SECS / 60} minutes.</li>{/if}
      <li>Keep rainshadow open until they're admitted; your client lets them in.</li>
    </ul>
    {#if invites.length > 0}
      <details class="list">
        <summary>Your invites ({invites.filter((i) => !i.used).length} unused)</summary>
        <ul>
          {#each invites as i (i.id)}
            <li>
              <span class="mono">{i.id}</span>
              <span class="dim">{new Date(i.created_ms).toLocaleString()}</span>
              {#if i.used}
                <span class="used">used</span>
              {:else}
                <button class="btn ghost" onclick={() => revoke(i.id)}>Revoke</button>
              {/if}
            </li>
          {/each}
        </ul>
      </details>
    {/if}
  {/if}
  {#snippet actions()}
    <button class="btn" onclick={mint}>New link</button>
    <button class="btn" onclick={() => app.close()}>Done</button>
  {/snippet}
</Dialog>

<style>
  .copy {
    width: 100%;
    margin-bottom: 14px;
  }
  .link {
    font-size: 11.5px;
    word-break: break-all;
  }
  .fpbox {
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--bg-sunk);
  }
  .label {
    font-size: 11px;
    color: var(--fg-faint);
  }
  .fp {
    font-size: 13px;
    margin: 2px 0;
  }
  .small {
    font-size: 11.5px;
  }
  .notes {
    margin: 12px 0 4px;
    padding-left: 18px;
    font-size: 12px;
  }
  .list {
    margin-top: 8px;
    font-size: 12px;
  }
  .list ul {
    margin: 6px 0 0;
    padding: 0;
    list-style: none;
  }
  .list li {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 2px 0;
  }
  .used {
    color: var(--fg-faint);
  }
</style>
