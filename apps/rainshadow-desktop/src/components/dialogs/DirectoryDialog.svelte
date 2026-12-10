<!-- Channel directory (/list, GUI.md §4.7): listed channels with topic, members and group, Join
     buttons (not for invite-only ones I'm not in), plus the secret channels I'm in (only I see
     those). -->
<script lang="ts">
  import { onMount } from "svelte";
  import type { ChannelDto } from "../../lib/api";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import Sigil from "../Sigil.svelte";

  let { network }: { network: string } = $props();
  const app = useApp();
  const net = $derived(app.net(network));

  let chans = $state<ChannelDto[] | null>(null);
  let error = $state<string | null>(null);
  let filter = $state("");

  const shown = $derived(
    (chans ?? []).filter((c) => {
      const f = filter.toLowerCase();
      return !f || c.display.includes(f) || c.topic.toLowerCase().includes(f) || !!c.group?.toLowerCase().includes(f);
    }),
  );

  async function load() {
    try {
      chans = await app.backend.listChannels(network);
    } catch (e) {
      error = errText(e);
      chans = [];
    }
  }
  onMount(load);
  // Someone renamed, regrouped or locked a channel while this is open.
  let seen = app.directoryRev;
  $effect(() => {
    if (app.directoryRev !== seen) {
      seen = app.directoryRev;
      void load();
    }
  });

  async function join(c: ChannelDto) {
    try {
      // A channel is its group: open mine by its buffer, join an open one by name.
      const b = c.buffer ?? (await app.backend.joinChannel(network, c.name));
      app.close();
      app.goTo(b);
    } catch (e) {
      error = errText(e);
    }
  }
</script>

<Dialog title="Channels in {net?.name ?? ''}" onclose={() => app.close()} command="/list" testid="directory-dialog" width={560}>
  <input class="input filter" placeholder="Filter channels" bind:value={filter} aria-label="Filter channels" />
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
  {#if chans === null}
    <p class="dim">loading…</p>
  {:else if shown.length === 0}
    <p class="dim">No channels{filter ? " match" : " yet"}. Create one with “New channel”.</p>
  {:else}
    <ul class="chans">
      {#each shown as c (`${c.closed ? "secret" : "open"}:${c.display}`)}
        <li>
          <div class="meta">
            <div class="name">
              {#if c.closed}<Sigil secret />{c.display.replace(/^#/, "")}{:else}{c.display}{/if}{#if c.closed}<span class="dim kind"> · secret</span>{:else if c.invite_only}<span class="dim kind"
                  > · invite-only</span
                >{/if}{#if c.member_count !== null}<span class="dim count"> · {c.member_count}</span>{/if}{#if c.group}<span class="group"
                  >{c.group}</span
                >{/if}
            </div>
            <div class="topic dim">{c.topic || "no topic"}</div>
          </div>
          {#if c.invite_only && !c.joined}
            <span class="dim inv" title="ask someone in it to /invite you" data-testid="dir-invite-only-{c.display}">invite-only</span>
          {:else}
            <button class="btn" class:primary={!c.joined} onclick={() => join(c)} data-testid="dir-join-{c.display}">{c.joined ? "Open" : "Join"}</button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
  {#snippet actions()}
    <button class="btn" onclick={() => app.open({ kind: "new_channel", network })}>New channel…</button>
    <button class="btn" onclick={() => app.close()}>Close</button>
  {/snippet}
</Dialog>

<style>
  .filter {
    width: 100%;
    margin-bottom: 10px;
  }
  .chans {
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 340px;
    overflow-y: auto;
  }
  .chans li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 4px;
    border-bottom: 1px solid var(--border);
  }
  .meta {
    flex: 1;
    min-width: 0;
  }
  .name {
    font-weight: 650;
  }
  .count,
  .kind {
    font-weight: 400;
  }
  .group {
    margin-left: 8px;
    padding: 0 6px;
    border-radius: 8px;
    background: var(--bg-active);
    color: var(--fg-dim);
    font-size: 11px;
    font-weight: 500;
  }
  .inv {
    font-size: 12px;
    white-space: nowrap;
  }
  .topic {
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
