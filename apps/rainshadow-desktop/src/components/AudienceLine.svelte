<!--
  The audience line above the composer (trust P1): "Sealed for muninn, corvus, poe and you"
  and, on the right, the one fact that matters for this kind of buffer. Over six people it
  collapses to "Sealed for 23 people · who?" (who? opens Who can read). Updates live with
  members_changed (the member list is refreshed by the state module).
-->
<script lang="ts">
  import { bufferKey, type BufferRef } from "../lib/api";
  import { audience } from "../lib/conversation";
  import { nickColorVar } from "../lib/format";
  import { useApp } from "../lib/state/context";

  let { buffer }: { buffer: BufferRef } = $props();
  const app = useApp();

  const a = $derived.by(() => {
    if (buffer.kind === "status" || buffer.kind === "network") return null;
    const v = app.view(bufferKey(buffer));
    const members = app.members[bufferKey(buffer)];
    if (!v || (!members && buffer.kind === "channel")) return null;
    return audience({
      kind: buffer.kind,
      others: (members ?? []).filter((m) => !m.is_me).map((m) => m.nick),
      closed: v.dto.closed,
      inviteOnly: v.dto.invite_only,
      title: v.dto.title,
      network: app.net(buffer.network)?.name ?? "the network",
    });
  });

  function who() {
    app.shell.whoOpen = true;
  }
</script>

{#if a}
  <div class="audience" data-testid="audience-line">
    <span class="lead">
      {#if a.more}
        {a.lead} {a.more} people · <button class="who" onclick={who}>who?</button>
      {:else if a.names.length === 0}
        {a.lead} you only
      {:else}
        {a.lead}
        {#each a.names as n, i (n)}<b style:color={nickColorVar(n)}>{n}</b>{i < a.names.length - 1 ? ", " : ""}{/each} and you
      {/if}
    </span>
    <span class="fact">{a.fact}</span>
  </div>
{/if}

<style>
  .audience {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 16px;
    padding: 0 2px 6px;
    font-size: 12px;
    color: var(--fg-muted);
    min-width: 0;
  }
  .lead {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  b {
    font-weight: 500;
    unicode-bidi: isolate;
  }
  .fact {
    flex: none;
    max-width: 50%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .who {
    min-height: 20px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--link);
    font: inherit;
    text-decoration: underline;
    text-underline-offset: 2px;
  }
</style>
