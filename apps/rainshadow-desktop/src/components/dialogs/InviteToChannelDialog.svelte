<!-- Invite to channel (GUI.md §4.8): pick network members who aren't in the channel. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { bufferKey, type BufferRef, type MemberDto } from "../../lib/api";
  import { nickColorVar } from "../../lib/format";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";

  let { channel }: { channel: BufferRef & { kind: "channel" } } = $props();
  const app = useApp();
  /** Display name (`#name~tag` if closed): a channel is its group, not its name. */
  const name = $derived(app.view(bufferKey(channel))?.dto.title ?? "channel");

  let candidates = $state<MemberDto[] | null>(null);
  let error = $state<string | null>(null);

  onMount(async () => {
    try {
      const [all, inChan] = await Promise.all([
        app.backend.names({ kind: "network", network: channel.network }),
        app.backend.names(channel),
      ]);
      const have = new Set(inChan.map((m) => m.id));
      candidates = all.filter((m) => !have.has(m.id) && !m.is_me);
    } catch (e) {
      error = errText(e);
      candidates = [];
    }
  });

  async function invite(m: MemberDto) {
    try {
      await app.backend.invite(channel, m.nick);
      app.toast(`invited ${m.nick} to ${name}`);
      app.close();
    } catch (e) {
      error = errText(e);
    }
  }
</script>

<Dialog title="Invite to {name}" onclose={() => app.close()} command="/invite <nick> {name}" testid="invite-channel-dialog">
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
  {#if candidates === null}
    <p class="dim">loading…</p>
  {:else if candidates.length === 0}
    <p class="dim">Everyone in the network is already here.</p>
  {:else}
    <ul class="people">
      {#each candidates as m (m.id)}
        <li>
          <span style:color={nickColorVar(m.nick)}>{m.op ? "@" : ""}{m.nick}</span>
          <span class="fp mono dim">{m.fingerprint}</span>
          <button class="btn" onclick={() => invite(m)}>Invite</button>
        </li>
      {/each}
    </ul>
  {/if}
</Dialog>

<style>
  .people {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .people li {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 0;
    border-bottom: 1px solid var(--border);
  }
  .fp {
    flex: 1;
    font-size: 10.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
