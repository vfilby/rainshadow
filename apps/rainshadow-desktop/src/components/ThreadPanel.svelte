<!--
  Thread in the right column (REDESIGN §2.3; calm P6, nav P4). 468px. The root is set once,
  larger (sans 15/500, never serif), as the subject; replies run like the main column (Letter
  runs); replies that arrive while it's open sit under a "new" horizon. The header names who
  replied and has the follow toggle; the composer says what a reply does. Esc closes.
-->
<script lang="ts">
  import { tick, untrack } from "svelte";
  import { bufferKey } from "../lib/api";
  import { andList, buildRows } from "../lib/conversation";
  import { lineTime, nickColorVar } from "../lib/format";
  import type { ThreadView, UiLine } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import Avatar from "./Avatar.svelte";
  import Composer from "./Composer.svelte";
  import FileCard from "./FileCard.svelte";
  import Icon from "./Icon.svelte";
  import Markdown from "./Markdown.svelte";
  import MessageLine from "./MessageLine.svelte";

  let { thread }: { thread: ThreadView } = $props();
  const app = useApp();

  const root = $derived(thread.lines.find((l) => l.id === thread.root));
  const replies = $derived(thread.lines.filter((l) => l.id !== thread.root));
  const where = $derived(app.view(bufferKey(thread.buffer))?.dto.title ?? "");
  const who = $derived([...new Set(replies.map((l) => l.nick))]);
  const myNick = $derived(thread.buffer.kind === "status" ? null : app.myNick(thread.buffer.network));
  const following = $derived(app.isFollowing(thread.buffer, thread.root));
  const mentionRoot = $derived(!!root && !root.mine && root.mentions_me);
  /** The root's sender, for their avatar (SPEC §8.14); gone → the default. */
  const rootAvatar = $derived.by(() => {
    const r = root;
    if (!r || thread.buffer.kind === "status") return null;
    const match = (m: { id: string; nick: string }) => (r.from ? m.id === r.from : m.nick === r.nick);
    const ms = [...(app.members[bufferKey(thread.buffer)] ?? []), ...(app.members[bufferKey({ kind: "network", network: thread.buffer.network })] ?? [])];
    return ms.find(match)?.avatar ?? null;
  });

  /** Replies present when the thread finished loading; anything after is new. */
  let seen = $state<number | null>(null);
  $effect(() => {
    if (!thread.loading && seen === null) seen = untrack(() => replies.length);
  });
  const dividerKey = $derived(seen !== null && replies.length > seen ? replies[seen]!._k : null);
  const rows = $derived(buildRows(replies, { density: "letter", dividerKey }));

  // Its summary (C15: following, repliers). The core auto-follows when you start or reply;
  // `thread_updated` keeps it current after this.
  $effect(() => {
    const { buffer, root } = thread;
    app.backend.threadSummary(buffer, root).then(
      (t) => (app.threadInfo[`${bufferKey(buffer)}|${root}`] = t),
      () => {},
    );
  });

  /** Bots at work in this thread (SPEC §8.13), at the bottom of its replies. */
  const activity = $derived(app.activityInThread(thread.buffer, thread.root));

  let list: HTMLDivElement | undefined = $state();
  $effect(() => {
    void replies.length;
    void activity.length;
    void tick().then(() => {
      if (list) list.scrollTop = list.scrollHeight;
    });
  });

  const subtitle = $derived(
    root
      ? `${root.mine ? "your" : `${root.nick}'s`} ${root.text.trim().endsWith("?") ? "question" : "message"} · ${replies.length} ${replies.length === 1 ? "reply" : "replies"}${who.length ? ` from ${andList(who.map((n) => (n === myNick ? "you" : n)))}` : ""}`
      : "",
  );
</script>

<aside class="thread" aria-label="Thread" data-testid="thread-panel">
  <header>
    <div class="titles">
      <h3>Thread{where ? ` in ${where}` : ""}</h3>
      {#if subtitle}<p class="sub">{subtitle}</p>{/if}
    </div>
    <button
      class="follow"
      class:on={following}
      aria-pressed={following}
      onclick={() => app.setFollowing(thread.buffer, thread.root, !following)}
      title={following ? "New replies show in For you and Catch-up. Click to stop." : "Show new replies in For you and Catch-up"}
      data-testid="thread-follow"
    >
      {#if following}<Icon name="check" size={13} /> following{:else}<Icon name="follow" size={13} /> Follow{/if}
    </button>
    <button class="close" aria-label="Close thread (Esc)" title="Close (Esc)" onclick={() => app.closeThread()}><Icon name="close" size={14} /></button>
  </header>
  <div class="list scroll" bind:this={list}>
    {#if thread.loading}
      <p class="dim pad">loading…</p>
    {:else}
      {#if root}
        <div class="root" class:mention={mentionRoot} data-testid="thread-root" data-msgid={root.id}>
          <div class="root-head">
            <Avatar id={root.from ?? root.nick} avatar={rootAvatar} size={24} />
            <span class="nick" style:color={nickColorVar(root.nick)}>{root.nick}</span>
            <time class="mono" title={new Date(root.ts_ms).toLocaleString()}>{lineTime(root.ts_ms)}</time>
          </div>
          {#if !root.file || root.text}
            <div class="root-text"><Markdown text={root.text} highlight={mentionRoot ? myNick : null} /></div>
          {/if}
          {#if root.file && root.id}<FileCard file={root.file} id={root.id} buffer={thread.buffer} sentMs={root.ts_ms} />{/if}
        </div>
      {/if}
      {#if replies.length === 0}
        <p class="empty">No replies yet. Replies stay in the thread; the conversation shows a reply count.</p>
      {/if}
      <div class="replies">
        {#each rows as row (row.key)}
          {#if row.type === "unread"}
            <div class="horizon" role="separator" data-testid="thread-horizon"><span>{replies.length - (seen ?? 0)} new</span></div>
          {:else if row.type === "line"}
            <MessageLine line={row.line as UiLine} buffer={thread.buffer} inThread density="letter" head={row.head} />
          {:else if row.type === "weather"}
            {#each row.lines as l (l._k)}<MessageLine line={l as UiLine} buffer={thread.buffer} inThread density="letter" />{/each}
          {/if}
        {/each}
      </div>
      {#if activity.length}
        <p class="activity" aria-live="polite" data-testid="thread-activity">{activity.join(" · ")}</p>
      {/if}
    {/if}
  </div>
  <Composer
    buffer={thread.buffer}
    threadRoot={thread.root}
    placeholder="Reply to the thread"
    hint="replies stay in the thread · the conversation shows a reply count"
  />
</aside>

<style>
  .thread {
    width: var(--thread-w, 468px);
    flex: none;
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-left: 1px solid var(--border);
    background: var(--bg-chat);
    /* Replies run like the main column's Letter runs, avatars in a narrow gutter. */
    --gutter: 38px;
    --avatar-size: 28px;
    --measure: 100%;
    --read-size: calc(var(--msg-size, 13px) + 1px);
  }
  header {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 14px 16px 12px 24px;
  }
  .titles {
    flex: 1;
    min-width: 0;
  }
  h3 {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
  }
  .sub {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--fg-muted);
  }
  .follow,
  .close {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-height: 26px;
    padding: 0 9px;
    border-radius: var(--radius, 7px);
    border: 1px solid var(--border-strong);
    background: transparent;
    color: var(--fg-dim);
    font-size: 12px;
    white-space: nowrap;
  }
  .follow.on {
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
    color: var(--accent);
  }
  .close {
    padding: 0 6px;
    border-color: transparent;
  }
  .follow:hover,
  .close:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .list {
    flex: 1;
    min-height: 0;
    padding: 4px 24px 12px;
  }
  .root {
    position: relative;
    padding: 6px 0 16px;
    margin-bottom: 4px;
    border-bottom: 1px solid var(--border);
  }
  .root-head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 4px;
  }
  .root-head .nick {
    font-size: 13.5px;
    font-weight: 600;
  }
  .root-head time {
    font-size: var(--text-xs, 11px);
    color: var(--fg-muted);
  }
  /* the subject: larger, sans (REDESIGN §0: no serif in working chrome) */
  .root-text {
    font-size: 15px;
    font-weight: 500;
    line-height: 1.5;
    color: var(--fg-strong, var(--fg));
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .replies :global(.line .gutter) {
    display: none;
  }
  .horizon {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 16px 0 0;
    font-size: 12px;
    color: var(--accent);
  }
  .horizon::after {
    content: "";
    flex: 1;
    border-top: 1px solid color-mix(in srgb, var(--accent) 55%, transparent);
  }
  .empty {
    margin: 16px 0;
    font-size: 12.5px;
    color: var(--fg-muted);
  }
  .pad {
    padding: 12px 0;
  }
  .activity {
    min-height: 24px;
    margin: 8px 0 0;
    font-size: 12px;
    font-style: italic;
    line-height: 24px;
    color: var(--fg-muted);
    opacity: 0.85;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
