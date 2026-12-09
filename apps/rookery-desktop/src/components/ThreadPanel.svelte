<!-- Thread panel (GUI.md §3): root on top, replies below, its own composer. Esc closes. -->
<script lang="ts">
  import { tick } from "svelte";
  import type { ThreadView } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import Composer from "./Composer.svelte";
  import MessageLine from "./MessageLine.svelte";

  let { thread }: { thread: ThreadView } = $props();
  const app = useApp();

  const root = $derived(thread.lines.find((l) => l.id === thread.root));
  const replies = $derived(thread.lines.filter((l) => l.id !== thread.root));
  let list: HTMLDivElement | undefined = $state();

  $effect(() => {
    void replies.length;
    void tick().then(() => {
      if (list) list.scrollTop = list.scrollHeight;
    });
  });
</script>

<aside class="thread" aria-label="Thread" data-testid="thread-panel">
  <header>
    <h3>Thread</h3>
    <button class="icon-btn" aria-label="Close thread (Esc)" title="Close (Esc)" onclick={() => app.closeThread()}>✕</button>
  </header>
  <div class="list scroll" bind:this={list}>
    {#if thread.loading}
      <p class="dim pad">loading…</p>
    {:else}
      {#if root}
        <div class="root">
          <MessageLine line={root} buffer={thread.buffer} inThread />
        </div>
      {/if}
      <div class="count dim">{replies.length} {replies.length === 1 ? "reply" : "replies"}</div>
      {#each replies as line (line._k)}
        <MessageLine {line} buffer={thread.buffer} inThread />
      {/each}
    {/if}
  </div>
  <Composer buffer={thread.buffer} threadRoot={thread.root} placeholder="Reply…" />
</aside>

<style>
  .thread {
    width: 360px;
    flex: none;
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-left: 1px solid var(--border);
    background: var(--bg-chat);
    --nick-col: 6.5em;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 8px 8px 14px;
    border-bottom: 1px solid var(--border);
  }
  h3 {
    margin: 0;
    font-size: 13px;
  }
  .list {
    flex: 1;
    min-height: 0;
    padding: 6px 0;
  }
  .root {
    padding-bottom: 6px;
    border-bottom: 1px solid var(--border);
  }
  .count {
    padding: 6px 16px;
    font-size: 11.5px;
  }
  .pad {
    padding: 12px 16px;
  }
</style>
