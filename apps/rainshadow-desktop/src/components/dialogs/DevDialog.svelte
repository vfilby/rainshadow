<!--
  Dev panel (SPEC §10.1, dev mode on): what the protocol is doing for one network. IDs,
  generation, epochs, mailboxes (inner → stored, cursor) and fingerprints from dev_info;
  "Check key" asks the server about the write key (dev_check_key). Display only, and never
  a secret: the write key shows as a short ID of its hash. Click a value to copy it.
  Members are MLS leaves: someone with two devices has two rows with the same member ID, so
  rows are not keyed by it. A render failure shows as an error, never a blank sheet.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { copyText, sameBuffer, type DevMailboxDto, type DevNetworkDto, type KeyStatusDto } from "../../lib/api";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";

  let { network }: { network: string } = $props();
  const app = useApp();

  let info = $state<DevNetworkDto | null>(null);
  let error = $state<string | null>(null);
  let key = $state<KeyStatusDto | null>(null);
  let keyErr = $state<string | null>(null);
  let checking = $state(false);

  const here = $derived.by(() => {
    const cur = app.current?.dto.id;
    if (!info || !cur || (cur.kind !== "channel" && cur.kind !== "query") || cur.network !== network) return null;
    return info.groups.find((g) => sameBuffer(g.buffer, cur)) ?? null;
  });

  async function load() {
    error = null;
    try {
      info = await app.backend.devInfo(network);
    } catch (e) {
      error = errText(e);
    }
  }

  onMount(() => {
    void load();
  });

  async function checkKey() {
    checking = true;
    keyErr = null;
    try {
      key = await app.backend.devCheckKey(network);
    } catch (e) {
      key = null;
      keyErr = errText(e);
    } finally {
      checking = false;
    }
  }

  async function copy(text: string) {
    if (text && (await copyText(app.backend, text))) app.toast("copied");
  }

  function secs(s: number): string {
    if (s < 60) return `${s}s`;
    const m = Math.floor(s / 60);
    return m < 60 ? `${m}m ${s % 60}s` : `${Math.floor(m / 60)}h ${m % 60}m`;
  }

  function when(ms: number): string {
    return ms ? new Date(ms).toLocaleString() : "?";
  }
</script>

{#snippet val(text: string, testid?: string)}
  {#if text}
    <button class="val mono" title="Copy" onclick={() => copy(text)} data-testid={testid}>{text}</button>
  {:else}
    <span class="none" data-testid={testid}>none yet</span>
  {/if}
{/snippet}

{#snippet mailbox(m: DevMailboxDto | null)}
  {#if m}
    <span class="mb">
      {@render val(m.inner)}<span class="arrow" aria-label="stored as">→</span>{@render val(m.stored)}<span class="cursor mono">cursor {m.cursor}</span>
    </span>
  {:else}
    <span class="none">none</span>
  {/if}
{/snippet}

<Dialog title="Dev · {info?.name ?? app.net(network)?.name ?? 'network'}" onclose={() => app.close()} command="/dev" testid="dev-dialog" width={720}>
  {#if error}
    <p class="error-text" role="alert" data-testid="dev-error">{error}</p>
  {:else if !info}
    <p class="dim">…</p>
  {:else}
    <svelte:boundary>
    <section>
      <h3>Network</h3>
      <dl>
        <dt>local network ID</dt><dd>{@render val(info.network_id, "dev-network-id")}</dd>
        <dt>server</dt><dd>{@render val(info.server_url)}</dd>
        <dt>server network ID</dt><dd>{@render val(info.server_network, "dev-server-network")}</dd>
        <dt>generation</dt><dd class="mono" data-testid="dev-generation">{info.generation}</dd>
        <dt>epoch</dt><dd class="mono" data-testid="dev-epoch">{info.epoch}</dd>
        <dt>write key</dt>
        <dd class="key">
          {@render val(info.write_key_id, "dev-write-key")}
          <span class={info.key_registered ? "ok" : "warn"}>{info.key_registered ? "registered" : "registration pending"}</span>
          <button class="btn ghost" onclick={checkKey} disabled={checking} data-testid="dev-check-key">{checking ? "Checking…" : "Check key"}</button>
          {#if key}
            <span class={key.valid ? "ok" : "warn"} data-testid="dev-key-status">
              {key.valid ? "valid" : "not valid"}{key.expires_in !== null ? ` · expires in ${secs(key.expires_in)}` : ""}
            </span>
          {:else if keyErr}
            <span class="error-text">{keyErr}</span>
          {/if}
        </dd>
        <dt>my member ID</dt><dd>{@render val(info.my_member, "dev-my-member")}</dd>
        <dt>my fingerprint</dt><dd>{@render val(info.my_fingerprint)}</dd>
      </dl>
    </section>

    <section data-testid="dev-buffer">
      <h3>This buffer</h3>
      {#if here}
        <dl>
          <dt>{here.kind}</dt><dd>{here.title}</dd>
          <dt>group ID</dt><dd>{@render val(here.group_id, "dev-group-id")}</dd>
          <dt>epoch</dt><dd class="mono">{here.epoch}</dd>
          <dt>members</dt><dd class="mono">{here.members}</dd>
          <dt>mailbox</dt><dd>{@render mailbox(here.mailbox)}</dd>
          <dt>previous mailbox</dt><dd>{@render mailbox(here.prev_mailbox)}</dd>
          {#if here.kind === "channel"}<dt>join slot</dt><dd>{@render mailbox(here.join_slot)}</dd>{/if}
        </dl>
      {:else}
        <p class="dim small">Open a channel or query on this network to see its group.</p>
      {/if}
    </section>

    <section>
      <h3>Mailboxes</h3>
      <p class="dim small">inner ID (what clients derive) → stored ID (what the server keeps), my cursor</p>
      <dl>
        <dt>network</dt><dd>{@render mailbox(info.network_mailbox)}</dd>
        <dt>previous network</dt><dd>{@render mailbox(info.prev_network_mailbox)}</dd>
        <dt>Welcome inbox</dt><dd>{@render mailbox(info.welcome_inbox)}</dd>
        <dt>previous Welcome inbox</dt><dd>{@render mailbox(info.prev_welcome_inbox)}</dd>
        <dt>KP store</dt><dd>{@render mailbox(info.kp_store)}</dd>
        <dt>invites</dt>
        <dd>
          {#if info.invites.length === 0}
            <span class="none">none open</span>
          {:else}
            <ul class="invites">
              {#each info.invites as i (i.id)}
                <li>{@render val(i.mailbox)} <span class="dim small">{when(i.created_ms)} → expires {when(i.expires_ms)}</span></li>
              {/each}
            </ul>
          {/if}
        </dd>
      </dl>
    </section>

    <section>
      <h3>Members ({info.members.length})</h3>
      <table data-testid="dev-members">
        <thead><tr><th>nick</th><th>member ID</th><th>fingerprint</th><th></th></tr></thead>
        <tbody>
          {#each info.members as m, i (`${i}:${m.member}:${m.fingerprint}`)}
            <tr>
              <td class:me={m.me}>{m.op ? "@" : ""}{m.nick}</td>
              <td>{@render val(m.member)}</td>
              <td>{@render val(m.fingerprint)}</td>
              <td class="dim small">{[m.op ? "op" : "", m.me ? "me" : ""].filter(Boolean).join(" · ")}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </section>
    {#snippet failed(e)}
      <p class="error-text" role="alert" data-testid="dev-error">Can't show this network's dev info: {errText(e)}</p>
    {/snippet}
    </svelte:boundary>
  {/if}
  {#snippet actions()}
    <button class="btn" onclick={load}>Refresh</button>
    <button class="btn" onclick={() => app.close()}>Close</button>
  {/snippet}
</Dialog>

<style>
  section {
    margin-bottom: 14px;
  }
  h3 {
    margin: 0 0 6px;
    font-size: 12px;
    letter-spacing: var(--tracking-label);
    color: var(--fg-muted);
  }
  dl {
    display: grid;
    grid-template-columns: 150px 1fr;
    gap: 3px 12px;
    margin: 0;
    font-size: 12px;
  }
  dt {
    color: var(--fg-dim);
  }
  dd {
    margin: 0;
    min-width: 0;
  }
  .val {
    border: 0;
    background: none;
    padding: 0 2px;
    margin: 0 -2px;
    border-radius: 4px;
    color: var(--fg);
    font-size: 11.5px;
    text-align: left;
    word-break: break-all;
    cursor: copy;
  }
  .val:hover {
    background: var(--bg-hover);
  }
  .none {
    color: var(--fg-muted);
    font-style: italic;
  }
  .mb {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 6px;
  }
  .arrow,
  .cursor {
    color: var(--fg-muted);
    font-size: 11px;
  }
  .key {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
  }
  .key .btn {
    height: 22px;
    font-size: 11.5px;
  }
  .ok {
    color: var(--fg-dim);
  }
  .warn {
    color: var(--mention);
  }
  .small {
    font-size: 11.5px;
  }
  section > .small {
    margin: 0 0 6px;
  }
  .invites {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
  }
  th {
    text-align: left;
    font-weight: 500;
    color: var(--fg-muted);
    padding: 2px 8px 2px 0;
  }
  td {
    padding: 2px 8px 2px 0;
    vertical-align: top;
  }
  .me {
    font-weight: 700;
  }
</style>
