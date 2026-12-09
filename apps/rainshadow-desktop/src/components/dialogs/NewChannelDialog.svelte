<!-- New channel (GUI.md §4.6): name (auto #), +i toggle; if an open channel exists, offer to join it. -->
<script lang="ts">
  import { onMount } from "svelte";
  import type { ChannelDto } from "../../lib/api";
  import { chanName } from "../../lib/format";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";

  let { network, initial = "" }: { network: string; initial?: string } = $props();
  const app = useApp();
  const net = $derived(app.net(network));

  // svelte-ignore state_referenced_locally
  let name = $state(initial.replace(/^#/, ""));
  let inviteOnly = $state(false);
  let error = $state<string | null>(null);
  let busy = $state(false);
  let existing = $state<ChannelDto[]>([]);

  onMount(async () => {
    try {
      existing = await app.backend.listChannels(network);
    } catch {
      existing = [];
    }
  });

  const full = $derived(chanName(name || ""));
  const clash = $derived(name.trim() ? existing.find((c) => c.name === full) : undefined);

  async function create(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    if (!name.trim()) return (error = "name the channel");
    busy = true;
    try {
      const b = await app.backend.createChannel(network, full, inviteOnly);
      app.close();
      app.goTo(b);
    } catch (err) {
      error = errText(err);
    } finally {
      busy = false;
    }
  }

  async function joinInstead() {
    try {
      const b = clash?.joined ? ({ kind: "channel", network, name: full } as const) : await app.backend.joinChannel(network, full);
      app.close();
      app.goTo(b);
    } catch (err) {
      error = errText(err);
    }
  }
</script>

<Dialog title="New channel in {net?.name ?? ''}" onclose={() => app.close()} command="/join {full}{inviteOnly ? ' +i' : ''}" testid="new-channel-dialog">
  <form id="new-channel" onsubmit={create}>
    <label class="field">
      <span>Name</span>
      <div class="hash">
        <span aria-hidden="true">#</span>
        <input class="input" bind:value={name} placeholder="general" autocomplete="off" data-testid="channel-name" />
      </div>
    </label>
    <label class="toggle">
      <input type="checkbox" bind:checked={inviteOnly} data-testid="channel-invite-only" />
      <span>
        <b>Invite-only (+i)</b><br />
        <span class="dim">Not listed in the directory; members are added with <code>/invite</code>. Equally encrypted either way.</span>
      </span>
    </label>
    {#if clash && !clash.invite_only}
      <div class="clash" role="status">
        {full} already exists{clash.joined ? " and you're in it" : ""}.
        <button type="button" class="btn" onclick={joinInstead} data-testid="join-instead">{clash.joined ? "Open it" : "Join it instead"}</button>
      </div>
    {/if}
    {#if error}<p class="error-text" role="alert">{error}</p>{/if}
  </form>
  {#snippet actions()}
    <button class="btn" onclick={() => app.close()}>Cancel</button>
    <button class="btn primary" type="submit" form="new-channel" disabled={busy} data-testid="create-channel">Create channel</button>
  {/snippet}
</Dialog>

<style>
  .hash {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 15px;
    color: var(--fg-faint);
  }
  .hash .input {
    flex: 1;
  }
  .toggle {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin-bottom: 12px;
    font-size: 12.5px;
  }
  .toggle input {
    margin-top: 3px;
  }
  .clash {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 10px;
    margin-bottom: 10px;
    border-radius: var(--radius);
    background: var(--accent-soft);
  }
</style>
