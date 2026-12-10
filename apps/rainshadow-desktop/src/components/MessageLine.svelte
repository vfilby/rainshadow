<!--
  One chat line (GUI.md §3 message pane): `HH:MM  nick  text`, IRC density.
  /me renders as `* nick text`; notices are dimmed. Replies get a one-line quote; thread
  roots a "↳ N replies" link; reactions are chips; hover shows actions.
-->
<script lang="ts">
  import { copyText, shortId, type BufferRef } from "../lib/api";
  import { toggleReaction } from "../lib/dispatch";
  import { hhmm, lineMentionsMe, nickColorVar, snippet } from "../lib/format";
  import { mdPlain } from "../lib/markdown";
  import { errText, type UiLine } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import FileCard from "./FileCard.svelte";
  import Markdown from "./Markdown.svelte";
  import ReactionPicker from "./ReactionPicker.svelte";

  let {
    line,
    buffer,
    parent = undefined,
    inThread = false,
    quote = true,
    onjump,
  }: {
    line: UiLine;
    buffer: BufferRef;
    /** The replied-to line, if loaded. */
    parent?: UiLine | undefined;
    inThread?: boolean;
    /** Show the one-line parent quote (false when the line above already shows it). */
    quote?: boolean;
    onjump?: (id: string) => void;
  } = $props();

  const app = useApp();
  const myNick = $derived(buffer.kind === "status" ? null : app.myNick(buffer.network));
  const mention = $derived(lineMentionsMe(line, myNick));
  const showIds = $derived(app.settings.show_msgids);

  let editing = $state(false);
  let draft = $state("");
  let picker = $state(false);
  let editError = $state<string | null>(null);

  function startEdit() {
    draft = line.text;
    editError = null;
    editing = true;
  }

  async function saveEdit() {
    const text = draft.trim();
    if (!line.id || !text || text === line.text) {
      editing = false;
      return;
    }
    try {
      await app.backend.edit(buffer, line.id, text);
      editing = false;
    } catch (e) {
      editError = errText(e);
    }
  }

  async function react(emoji: string) {
    picker = false;
    if (!line.id) return;
    try {
      await toggleReaction(app, buffer, line.id, emoji);
    } catch (e) {
      app.toast(errText(e));
    }
  }

  async function copyId() {
    if (!line.id) return;
    if (await copyText(app.backend, line.id)) app.toast(`copied message id ${shortId(line.id)}`);
  }

  async function markUnread() {
    if (!line.id) return;
    try {
      await app.backend.markUnread(buffer, line.id);
      app.toast("marked unread from here");
    } catch (e) {
      app.toast(errText(e));
    }
  }

  function reply() {
    if (!line.id) return;
    void app.openThread(buffer, line.id);
  }

  function focusSelect(el: HTMLTextAreaElement) {
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }
</script>

{#snippet queued()}{#if line.state === "pending"}<span
      class="queued"
      title="Queued: sent automatically when the server is back"
      aria-label="queued, not sent yet"
      data-testid="line-pending">◷</span
    >{/if}{/snippet}

<div
  class="line {line.kind}"
  class:mention
  class:mine={line.mine}
  class:local={line.local}
  class:pending={line.state === "pending"}
  class:failed={line.state === "failed"}
  class:editing
  class:has-file={!!line.file}
  id={line.id ? `msg-${line.id}` : undefined}
  data-testid="line"
  data-kind={line.kind}
  data-msgid={line.id ?? ""}
  data-state={line.state}
>
  {#if line.reply_to && !inThread && quote}
    <button class="quote" onclick={() => line.reply_to && onjump?.(line.reply_to)} title="Jump to the original message">
      <span aria-hidden="true">↳</span>
      {#if parent}
        <b style:color={nickColorVar(parent.nick)}>{parent.nick}:</b> {snippet(mdPlain(parent.text), 90)}
      {:else}
        <span class="dim">reply to {shortId(line.reply_to)}</span>
      {/if}
    </button>
  {/if}

  <div class="main">
    <time class="ts mono" datetime={new Date(line.ts_ms).toISOString()} title={new Date(line.ts_ms).toLocaleString()}>{hhmm(line.ts_ms)}</time>

    {#if line.kind === "notice"}
      <span class="nick marker mono">{line.nick}</span>
      <span class="text notice-text">{line.text}</span>
    {:else if line.kind === "action"}
      <span class="nick marker">*</span>
      <div class="text action-text"><Markdown text={line.text}>{#snippet lead()}<b style:color={nickColorVar(line.nick)}>{line.nick}</b>{" "}{/snippet}{#snippet tail()}{@render queued()}{/snippet}</Markdown></div>
    {:else}
      <span class="nick" style:color={nickColorVar(line.nick)} title={line.nick}>{line.nick}</span>
      {#if editing}
        <form class="edit" onsubmit={(e) => { e.preventDefault(); void saveEdit(); }}>
          <textarea
            class="input"
            rows="2"
            aria-label="Edit message"
            bind:value={draft}
            onkeydown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void saveEdit(); }
              if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); editing = false; }
            }}
            {@attach focusSelect}
          ></textarea>
          <div class="edit-hint">
            <span>↩ save · esc cancel</span>
            {#if editError}<span class="error-text">{editError}</span>{/if}
          </div>
        </form>
      {:else}
        <div class="text"
          >{#if !line.file || line.text}<Markdown text={line.text}
            >{#snippet lead()}{#if line.reply_to && !inThread && !quote}<button
                  class="reply-mark"
                  title="reply in the same thread"
                  aria-label="reply, jump to the original message"
                  onclick={() => line.reply_to && onjump?.(line.reply_to)}>↳</button
                >{/if}{/snippet}{#snippet tail()}{#if line.edited}<span class="edited"> (edited)</span>{/if}{@render queued()}{/snippet}</Markdown
          >{/if}{#if line.file && line.id}<FileCard file={line.file} id={line.id} {buffer} />{#if !line.text}{@render queued()}{/if}{/if}</div
        >
      {/if}
    {/if}

    {#if line.id && showIds}
      <span class="id mono" title={line.id}>{shortId(line.id)}</span>
    {/if}
  </div>

  {#if line.state === "failed"}
    <div class="below failed-row" role="alert" data-testid="line-failed">
      <span class="why">Not sent{line.failure ? `: ${line.failure}` : ""}</span>
      <button class="link-btn" onclick={() => app.retryFailed(line)} data-testid="line-retry">Retry</button>
      <button class="link-btn" onclick={() => app.discardPending(line)} data-testid="line-dismiss">Discard</button>
    </div>
  {/if}

  {#if line.reactions.length > 0 || (line.reply_count > 0 && !inThread)}
    <div class="below">
      {#each line.reactions as r (r.emoji)}
        {@const minePressed = !!myNick && r.nicks.includes(myNick)}
        <button
          class="chip"
          class:pressed={minePressed}
          aria-pressed={minePressed}
          title={r.nicks.join(", ")}
          data-testid="reaction"
          onclick={() => react(r.emoji)}
        >
          <span>{r.emoji}</span><span class="count">{r.nicks.length}</span>
        </button>
      {/each}
      {#if line.reply_count > 0 && !inThread && line.id}
        {@const fresh = app.threadNew.has(line.id)}
        <button class="thread-link" class:fresh data-testid="thread-link" onclick={reply}>
          ↳ {line.reply_count} {line.reply_count === 1 ? "reply" : "replies"}{#if fresh}<span class="new" data-testid="thread-new">&nbsp;· new</span>{/if}&nbsp;▸
        </button>
      {/if}
    </div>
  {/if}

  {#if line.id && !editing && line.kind !== "notice"}
    <div class="actions" role="toolbar" aria-label="Message actions">
      {#if !inThread}
        <button class="icon-btn" aria-label="Reply in thread" title="Reply" onclick={reply} data-testid="act-reply">↩</button>
      {/if}
      <button class="icon-btn" aria-label="React" title="React" onclick={() => (picker = !picker)} data-testid="act-react">☺</button>
      {#if line.mine}
        <button class="icon-btn" aria-label="Edit" title="Edit" onclick={startEdit} data-testid="act-edit">✎</button>
      {/if}
      {#if !line.mine}
        <button class="icon-btn" aria-label="Mark unread from here" title="Mark unread from here" onclick={markUnread}>◔</button>
      {/if}
      {#if line.state === "pending"}
        <button class="icon-btn" aria-label="Discard queued message" title="Discard (don't send)" onclick={() => app.discardPending(line)} data-testid="act-discard">✕</button>
      {/if}
      <button class="icon-btn idbtn mono" aria-label="Copy message id" title="Copy message id" onclick={copyId}>#{shortId(line.id)}</button>
    </div>
  {/if}

  {#if picker}
    <ReactionPicker onpick={react} onclose={() => (picker = false)} />
  {/if}
</div>

<style>
  .line {
    position: relative;
    padding: 1px 16px 1px 13px;
    border-left: 3px solid transparent;
  }
  .line:hover {
    background: var(--bg-hover);
  }
  .line.mention {
    background: var(--mention-soft);
    border-left-color: var(--mention);
  }
  .line.pending .text,
  .line.pending .nick {
    opacity: 0.55;
  }
  .queued {
    margin-left: 6px;
    color: var(--fg-faint);
    font-size: 0.9em;
  }
  .line.failed .text {
    color: var(--danger);
  }
  .below.failed-row {
    font-size: 12px;
    color: var(--danger);
    gap: 10px;
  }
  .link-btn {
    border: 0;
    padding: 0;
    background: transparent;
    color: var(--accent);
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }
  .line.local .text,
  .line.local .nick {
    color: var(--fg-dim);
  }
  .main {
    display: grid;
    grid-template-columns: 3.4em var(--nick-col) 1fr auto;
    column-gap: 10px;
    align-items: baseline;
  }
  .ts {
    font-size: 11px;
    color: var(--fg-faint);
  }
  /* A file line is taller than one row: time and nick sit at its top, not its baseline. */
  .has-file .main {
    align-items: start;
  }
  .has-file .ts {
    padding-top: 3px;
  }
  /* Remote strings are isolated so bidi controls (already stripped by the bridge) or RTL
     text can't reorder the surrounding line. */
  .nick,
  .text,
  .quote b,
  .action-text b {
    unicode-bidi: isolate;
  }
  .reply-mark {
    border: 0;
    padding: 0 4px 0 0;
    background: transparent;
    color: var(--fg-faint);
    font: inherit;
  }
  .reply-mark:hover {
    color: var(--fg);
  }
  .nick {
    text-align: right;
    font-weight: 650;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .marker {
    color: var(--fg-faint);
    font-weight: 400;
  }
  .text {
    font-family: var(--font-msg);
    font-size: var(--msg-size, 13px);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--fg);
    min-width: 0;
  }
  .notice .text {
    color: var(--fg-dim);
    font-size: 12px;
  }
  .action-text {
    font-style: italic;
  }
  .edited {
    color: var(--fg-faint);
    font-size: 11px;
  }
  .id {
    font-size: 10.5px;
    color: var(--fg-faint);
  }
  .quote {
    display: block;
    max-width: 100%;
    margin: 2px 0 0 calc(3.4em + var(--nick-col) + 20px);
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--fg-dim);
    font-size: 11.5px;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .quote:hover {
    color: var(--fg);
  }
  .below {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin: 2px 0 3px calc(3.4em + var(--nick-col) + 20px);
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 20px;
    padding: 0 7px;
    border-radius: 10px;
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    font-size: 12px;
  }
  .chip:hover {
    border-color: var(--accent);
  }
  .chip.pressed {
    background: var(--accent-soft);
    border-color: var(--accent);
  }
  .count {
    font-size: 11px;
    color: var(--fg-dim);
  }
  .thread-link {
    height: 20px;
    padding: 0 6px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--accent);
    font-size: 12px;
    font-weight: 600;
  }
  .thread-link.fresh .new {
    color: var(--mention, var(--danger));
    font-weight: 650;
  }
  .thread-link:hover {
    background: var(--accent-soft);
  }
  .actions {
    position: absolute;
    z-index: 5;
    top: -12px;
    right: 14px;
    display: none;
    gap: 1px;
    padding: 2px;
    border-radius: var(--radius);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.25);
  }
  .line:hover .actions,
  .line:focus-within .actions {
    display: flex;
  }
  .idbtn {
    width: auto;
    padding: 0 6px;
    font-size: 11px;
  }
  .edit {
    min-width: 0;
  }
  .edit textarea {
    width: 100%;
    font-family: var(--font-msg);
  }
  .edit-hint {
    display: flex;
    gap: 12px;
    font-size: 11px;
    color: var(--fg-faint);
  }
  .line.editing {
    background: var(--accent-soft);
  }
</style>
