<!--
  The audience line above the composer (trust P1), shown only when it matters: when the
  people who can read this buffer changed since you last wrote here (or since you opened it).
  "granny joined · now sealed for blackberry, ruffles, granny and you". Sending acknowledges it
  (`acknowledgeAudience`). The standing audience lives in the title bar's kind pill and the
  Who can read panel, so the composer stays clear the rest of the time.
-->
<script lang="ts" module>
  import { SvelteMap } from "svelte/reactivity";

  /** Per buffer: the member nicks (sorted) you last wrote to. In memory: a relaunch starts fresh. */
  const seen = new SvelteMap<string, string[]>();
  const current = new Map<string, string[]>();

  /** Called by the composer after a successful send: the audience is now the one you wrote to. */
  export function acknowledgeAudience(key: string): void {
    const now = current.get(key);
    if (now) seen.set(key, now);
  }
</script>

<script lang="ts">
  import { bufferKey, type BufferRef } from "../lib/api";
  import { audience } from "../lib/conversation";
  import { nickColorVar } from "../lib/format";
  import { useApp } from "../lib/state/context";

  let { buffer }: { buffer: BufferRef } = $props();
  const app = useApp();
  const key = $derived(bufferKey(buffer));

  const others = $derived.by(() => {
    if (buffer.kind !== "channel") return null; // a query's audience can't change
    const members = app.members[key];
    if (!members) return null;
    return members.filter((m) => !m.is_me).map((m) => m.nick).sort();
  });

  // Remember the first audience seen for this buffer; later differences are "changes".
  $effect(() => {
    if (!others) return;
    current.set(key, others);
    if (!seen.has(key)) seen.set(key, others);
  });

  const change = $derived.by(() => {
    const before = seen.get(key);
    if (!others || !before) return null;
    const joined = others.filter((n) => !before.includes(n));
    const left = before.filter((n) => !others.includes(n));
    if (joined.length === 0 && left.length === 0) return null;
    return { joined, left };
  });

  const a = $derived.by(() => {
    if (!change) return null;
    const v = app.view(key);
    if (!v || buffer.kind !== "channel") return null;
    return audience({
      kind: buffer.kind,
      others: others ?? [],
      closed: v.dto.closed,
      inviteOnly: v.dto.invite_only,
      title: v.dto.title,
      network: app.net(buffer.network)?.name ?? "the network",
    });
  });

  function who() {
    app.shell.openWho("members");
  }
</script>

{#if a && change}
  <div class="audience" role="status" data-testid="audience-line">
    <span class="what">
      {#each change.joined as n, i (n)}<b style:color={nickColorVar(n)}>{n}</b>{i < change.joined.length - 1 ? ", " : ""}{/each}{#if change.joined.length}&nbsp;joined{/if}{#if change.joined.length && change.left.length} · {/if}{#each change.left as n, i (n)}<b style:color={nickColorVar(n)}>{n}</b>{i < change.left.length - 1 ? ", " : ""}{/each}{#if change.left.length}&nbsp;left{/if}
    </span>
    <span class="lead">
      · now
      {#if a.more}
        {a.lead.toLowerCase()} {a.more} people · <button class="who" onclick={who}>who?</button>
      {:else if a.names.length === 0}
        {a.lead.toLowerCase()} you only
      {:else}
        {a.lead.toLowerCase()}
        {#each a.names as n, i (n)}<b style:color={nickColorVar(n)}>{n}</b>{i < a.names.length - 1 ? ", " : ""}{/each} and you
      {/if}
    </span>
  </div>
{/if}

<style>
  .audience {
    display: flex;
    align-items: baseline;
    gap: 6px;
    margin: 0 4px 8px;
    font-size: 12px;
    color: var(--fg-muted);
    min-width: 0;
    animation: fade-in var(--dur-base, 180ms) var(--ease-settle, ease);
  }
  .what {
    flex: none;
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
