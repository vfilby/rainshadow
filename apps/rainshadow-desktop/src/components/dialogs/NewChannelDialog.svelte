<!-- New channel (GUI.md §4.6): name (auto #), open or secret; if an open channel exists, offer to join it.
     A secret channel is always a new one, even if I'm in secret channels of that name: each shows its tag. -->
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
  let name = $state(dashed(initial.replace(/^#/, "")));
  let closed = $state(false);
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

  // Channel names have no spaces: typing one gives a dash, keeping the caret where it was.
  function dashed(s: string) {
    return s.replace(/\s/g, "-");
  }
  function onNameInput(e: Event) {
    const el = e.currentTarget as HTMLInputElement;
    if (!/\s/.test(el.value)) return;
    const at = el.selectionStart;
    name = el.value = dashed(el.value);
    el.setSelectionRange(at, at);
  }

  const full = $derived(chanName(name || ""));
  // An open channel of that name (in the directory), or secret ones I'm already in.
  const clash = $derived(name.trim() ? existing.find((c) => c.name === full && !c.closed) : undefined);
  const mine = $derived(name.trim() ? existing.find((c) => c.name === full && c.closed) : undefined);

  async function create(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    if (!name.trim()) return (error = "name the channel");
    busy = true;
    try {
      const b = await app.backend.createChannel(network, full, closed);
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
      const b = clash?.buffer ?? (await app.backend.joinChannel(network, full));
      app.close();
      app.goTo(b);
    } catch (err) {
      error = errText(err);
    }
  }
</script>

<Dialog title="New channel in {net?.name ?? ''}" onclose={() => app.close()} command="/join {full}{closed ? ' secret' : ''}" testid="new-channel-dialog">
  <form id="new-channel" onsubmit={create}>
    <label class="field">
      <span>Name</span>
      <div class="hash">
        <span aria-hidden="true">#</span>
        <input class="input" bind:value={name} oninput={onNameInput} placeholder="general" autocomplete="off" data-testid="channel-name" />
      </div>
    </label>
    <fieldset class="kind">
      <legend class="sr-only">Kind</legend>
      <label class="toggle">
        <input type="radio" name="kind" value={false} bind:group={closed} data-testid="channel-open" />
        <span>
          <b>Open</b><br />
          <span class="dim">Listed in the network's directory; anyone on the network can join.</span>
        </span>
      </label>
      <label class="toggle">
        <input type="radio" name="kind" value={true} bind:group={closed} data-testid="channel-closed" />
        <span>
          <b>Secret</b><br />
          <span class="dim"
            >Not listed, and its name stays hidden from everyone outside it, even other network members. Members add
            people with <code>/invite</code>. Equally encrypted either way.</span
          >
        </span>
      </label>
    </fieldset>
    {#if closed && mine?.buffer}
      {@const b = mine.buffer}
      <div class="clash" role="status" data-testid="closed-exists">
        You're already in {mine.display}. Creating makes another secret {full}, shown with its own tag.
        <button type="button" class="btn" onclick={() => (app.close(), app.goTo(b))}>Open {mine.display}</button>
      </div>
    {:else if !closed && clash}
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
    color: var(--fg-muted);
  }
  .hash .input {
    flex: 1;
  }
  .kind {
    border: 0;
    padding: 0;
    margin: 0;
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
