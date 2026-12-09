<!-- Channel directory (/list, GUI.md §4.7): open channels with topic and members, Join buttons,
     plus the closed channels I'm in (only I see those). -->
<script lang="ts">
  import { onMount } from "svelte";
  import type { ChannelDto } from "../../lib/api";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";

  let { network }: { network: string } = $props();
  const app = useApp();
  const net = $derived(app.net(network));

  let chans = $state<ChannelDto[] | null>(null);
  let error = $state<string | null>(null);
  let filter = $state("");

  const shown = $derived((chans ?? []).filter((c) => !filter || c.name.includes(filter.toLowerCase()) || c.topic.toLowerCase().includes(filter.toLowerCase())));

  async function load() {
    try {
      chans = await app.backend.listChannels(network);
    } catch (e) {
      error = errText(e);
      chans = [];
    }
  }
  onMount(load);

  async function join(c: ChannelDto) {
    try {
      const b = c.joined ? ({ kind: "channel", network, name: c.name } as const) : await app.backend.joinChannel(network, c.name);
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
      {#each shown as c (`${c.closed ? "closed" : "open"}:${c.name}`)}
        <li>
          <div class="meta">
            <div class="name">{c.closed ? "🔒 " : ""}{c.name}{#if c.closed}<span class="dim kind"> · closed</span>{/if}{#if c.member_count !== null}<span class="dim count"> · {c.member_count}</span>{/if}</div>
            <div class="topic dim">{c.topic || "no topic"}</div>
          </div>
          <button class="btn" class:primary={!c.joined} onclick={() => join(c)} data-testid="dir-join-{c.name}">{c.joined ? "Open" : "Join"}</button>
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
  .count {
    font-weight: 400;
  }
  .topic {
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
