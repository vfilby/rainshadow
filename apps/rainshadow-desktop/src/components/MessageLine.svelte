<!--
  One chat line (REDESIGN §3). Two layouts:
  * Letter (calm P1): the run head carries the name and time; continuation lines show their
    time in the gutter on hover/focus. Text sits in the list's 66ch measure.
  * Log (calm P2): `HH:MM  nick  text`, one IRC line per message, ghost timestamps.
  Both: /me as `nick text` in italics, mentions mark the word (calm P4, audit A8), reactions
  name people (calm P9, A9), the thread hint is a sentence (calm P6), line actions are words
  (Reply · React · Edit · Mark unread · ⋯), states are written out (trust P3, audit U4):
  queued = cloud + "queued", failed = Retry / Discard, own sent lines open the message path.
  The line is one stop of the list's roving tabindex (audit A4); MessageList drives select mode.
-->
<script lang="ts">
  import { here } from "../lib/platform";
  import { bufferKey, copyText, shortId, type BufferRef } from "../lib/api";
  import { reactionText, type LineCommand } from "../lib/conversation";
  import { toggleReaction } from "../lib/dispatch";
  import { hhmm, lineMentionsMe, lineTime, nickColorVar, snippet } from "../lib/format";
  import { mdPlain } from "../lib/markdown";
  import { errText, type UiLine } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import Avatar from "./Avatar.svelte";
  import FileCard from "./FileCard.svelte";
  import Icon from "./Icon.svelte";
  import Markdown from "./Markdown.svelte";
  import MessagePath from "./MessagePath.svelte";
  import ReactionPicker from "./ReactionPicker.svelte";

  let {
    line,
    buffer,
    parent = undefined,
    inThread = false,
    quote = true,
    density = "letter",
    head = true,
    selected = false,
    tabindex = -1,
    hint = null,
    activity = null,
    command = null,
    onjump,
    onopenthread,
  }: {
    line: UiLine;
    buffer: BufferRef;
    /** The replied-to line, if loaded. */
    parent?: UiLine | undefined;
    inThread?: boolean;
    /** Show the one-line parent quote (false when the line above already shows it). */
    quote?: boolean;
    density?: "letter" | "log";
    /** Letter: first line of a run (shows the name and time). */
    head?: boolean;
    /** Keyboard selection (select mode). */
    selected?: boolean;
    tabindex?: number;
    /** Thread hint sentence under a root ("3 replies · ruffles, granny · last 18:51"). */
    hint?: { count: string; rest: string; fresh: string | null } | null;
    /** Bots answering this line (SPEC §8.13): "orcabot is thinking…"; opens its thread. */
    activity?: string | null;
    /** A select-mode key aimed at this line. */
    command?: LineCommand | null;
    onjump?: (id: string) => void;
    /** Open this line's thread: `reply` (the thread composer takes focus), `mouse`, or `key`
     *  (`t` in select mode: the line keeps focus). */
    onopenthread?: (line: UiLine, how: "reply" | "mouse" | "key") => void;
  } = $props();

  const app = useApp();
  const myNick = $derived(buffer.kind === "status" ? null : app.myNick(buffer.network));
  const mention = $derived(lineMentionsMe(line, myNick));
  const showIds = $derived(app.settings.show_msgids);
  const letter = $derived(density === "letter");
  /** Continuation lines' hover gutter: the time only (the run head and day line carry the date). */
  const time = $derived(hhmm(line.ts_ms));
  /** Run heads and Log lines: the date too for lines from before today. */
  const stamp = $derived(lineTime(line.ts_ms));
  const full = $derived(new Date(line.ts_ms).toLocaleString());
  const highlight = $derived(mention && myNick ? myNick : null);
  /** Who sent it, for their avatar (SPEC §8.14); gone (they left) → the default. */
  const sender = $derived.by(() => {
    if (buffer.kind === "status" || line.kind === "notice") return null;
    const match = (m: { id: string; nick: string }) => (line.from ? m.id === line.from : m.nick === line.nick);
    return (
      (app.members[bufferKey(buffer)] ?? []).find(match) ??
      (app.members[bufferKey({ kind: "network", network: buffer.network })] ?? []).find(match) ??
      null
    );
  });

  let editing = $state(false);
  let draft = $state("");
  let picker = $state(false);
  let more = $state(false);
  let path = $state(false);
  let editError = $state<string | null>(null);
  let reactBtn: HTMLButtonElement | undefined = $state();
  let pathBtn: HTMLButtonElement | undefined = $state();

  // Select-mode keys arrive as commands (MessageList owns the keys).
  let lastCmd = 0;
  $effect(() => {
    const c = command;
    if (!c || c.n === lastCmd) return;
    lastCmd = c.n;
    if (c.action === "react") picker = true;
    else if (c.action === "edit") startEdit();
    else if (c.action === "why") path = !path;
    else if (c.action === "copy") void copyId();
    else if (c.action === "unread") void markUnread();
  });

  function startEdit() {
    if (!line.mine || !line.id) return;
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
    closePicker();
    if (!line.id) return;
    try {
      await toggleReaction(app, buffer, line.id, emoji);
    } catch (e) {
      app.toast(errText(e));
    }
  }

  /** Close the picker and give focus back to whoever opened it (audit A12). */
  function closePicker() {
    picker = false;
    queueMicrotask(() => {
      if (reactBtn && reactBtn.offsetParent) reactBtn.focus();
      else root?.focus();
    });
  }

  async function copyId() {
    more = false;
    if (!line.id) return;
    if (await copyText(app.backend, line.id)) app.toast(`copied message id ${shortId(line.id)}`);
  }

  async function markUnread() {
    if (!line.id || line.mine) return;
    try {
      await app.markUnread(buffer, line.id);
      app.toast("marked unread from here");
    } catch (e) {
      app.toast(errText(e));
    }
  }

  function reply() {
    if (!line.id) return;
    if (onopenthread) onopenthread(line, "reply");
    else void app.openThread(buffer, line.id);
  }

  /** A nick opens the nick card (fe-shell), anchored on the name; whois if we don't know them. */
  async function openNick(e: MouseEvent) {
    if (buffer.kind === "status" || line.kind === "notice") return;
    const network = buffer.network;
    const anchor = e.currentTarget as HTMLElement;
    const known = (app.members[bufferKey(buffer)] ?? []).find((m) => (line.from ? m.id === line.from : m.nick === line.nick));
    try {
      const member = known ?? (await app.backend.whois(network, line.nick));
      app.shell.nickCard = { network, member, anchor };
    } catch {
      app.open({ kind: "whois", network, nick: line.nick });
    }
  }

  function focusSelect(el: HTMLTextAreaElement) {
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }

  let root: HTMLDivElement | undefined = $state();
</script>

{#snippet state()}{#if line.state === "pending"}<span class="queued" title="Queued on {here()}: it goes out when the server is back" data-testid="line-pending"
      ><Icon name="cloud" size={13} /> queued</span
    >{/if}{/snippet}

{#snippet nickName()}<button class="nick-btn" style:color={nickColorVar(line.nick)} onclick={openNick} tabindex="-1">{line.nick}</button>{/snippet}

{#snippet body()}
  {#if line.kind === "action"}
    <div class="text action-text">
      <Markdown text={line.text} {highlight}
        >{#snippet lead()}{#if letter}{@render nickName()}{:else}<b style:color={nickColorVar(line.nick)}>{line.nick}</b>{/if}{" "}{/snippet}{#snippet tail()}{@render state()}{/snippet}</Markdown
      >
    </div>
  {:else if line.kind === "notice"}
    <span class="text notice-text">{line.text}</span>
  {:else if editing}
    <form class="edit" onsubmit={(e) => { e.preventDefault(); void saveEdit(); }}>
      <textarea
        class="input"
        rows="2"
        aria-label="Edit message"
        bind:value={draft}
        onkeydown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void saveEdit(); }
          if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); editing = false; root?.focus(); }
          e.stopPropagation();
        }}
        {@attach focusSelect}
      ></textarea>
      <div class="edit-hint">
        <span>↩ save · esc cancel · everyone who received the original still has it</span>
        {#if editError}<span class="error-text">{editError}</span>{/if}
      </div>
    </form>
  {:else}
    <div class="text"
      >{#if !line.file || line.text}<Markdown text={line.text} {highlight}
        >{#snippet lead()}{#if line.reply_to && !inThread && !quote}<button
              class="reply-mark"
              title="reply in the same thread"
              aria-label="reply, jump to the original message"
              onclick={() => line.reply_to && onjump?.(line.reply_to)}>↳</button
            >{/if}{/snippet}{#snippet tail()}{#if line.edited}<span
              class="edited"
              title="Everyone who received the original still has it."
              data-testid="edited"> (edited)</span
            >{/if}{@render state()}{/snippet}</Markdown
      >{/if}{#if line.file && line.id}<FileCard file={line.file} id={line.id} {buffer} sentMs={line.ts_ms} />{#if !line.text}{@render state()}{/if}{/if}</div
    >
  {/if}
{/snippet}

<!-- One stop of the list's roving tabindex (audit A4): focusable on purpose. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
  bind:this={root}
  class="line {line.kind} {density}"
  class:head
  class:mention
  class:mine={line.mine}
  class:local={line.local}
  class:pending={line.state === "pending"}
  class:failed={line.state === "failed"}
  class:editing
  class:selected
  class:in-thread={inThread}
  class:has-file={!!line.file}
  id={line.id ? `msg-${line.id}` : undefined}
  role="article"
  {tabindex}
  aria-current={selected ? "true" : undefined}
  data-testid="line"
  data-kind={line.kind}
  data-msgid={line.id ?? ""}
  data-state={line.state}
  data-head={head}
>
  {#if mention}<span class="sr-only">mentions you.</span>{/if}
  {#if line.reply_to && !inThread && quote}
    <button class="quote" onclick={() => line.reply_to && onjump?.(line.reply_to)} title="Jump to the original message">
      <span aria-hidden="true">↳</span>
      {#if parent}
        <b style:color={nickColorVar(parent.nick)}>{parent.nick}</b> {snippet(mdPlain(parent.text), 90)}
      {:else}
        <span class="dim">reply to {shortId(line.reply_to)}</span>
      {/if}
    </button>
  {/if}

  {#if letter}
    {#if head && line.kind === "privmsg"}
      <span class="face"><Avatar id={line.from ?? line.nick} avatar={sender?.avatar ?? null} size="var(--avatar-size, 36px)" /></span>
      <div class="run-head">
        {@render nickName()}
        <time class="ts mono" datetime={new Date(line.ts_ms).toISOString()} title={full}>{stamp}</time>
      </div>
    {/if}
    <time class="gutter mono" class:always={line.kind === "notice"} datetime={new Date(line.ts_ms).toISOString()} title={full} aria-hidden={head && line.kind === "privmsg"}>{time}</time>
    <div class="content">
      {@render body()}
    </div>
  {:else}
    <div class="main">
      <time class="ts mono" datetime={new Date(line.ts_ms).toISOString()} title={full}>{stamp}</time>
      {#if line.kind === "notice"}
        <span class="nick marker mono">{line.nick === "--" ? "" : line.nick}</span>
      {:else if line.kind === "action"}
        <span class="nick marker" aria-hidden="true">*</span>
      {:else}
        <span class="nick" style:color={nickColorVar(line.nick)} title={line.nick}
          ><Avatar id={line.from ?? line.nick} avatar={sender?.avatar ?? null} size="1.2em" /> {line.nick}</span
        >
      {/if}
      {@render body()}
    </div>
  {/if}

  {#if line.id && showIds}
    <span class="id mono" title={line.id}>{shortId(line.id)}</span>
  {/if}

  {#if line.id && line.state === "sent" && line.kind !== "notice" && !editing}
    <!-- trust P3: an ⓘ on hover, focus or selection, for every sent message (mine and others');
         keyboard: `i` in select mode, or ⋯ → About this message -->
    <button
      class="path-word"
      bind:this={pathBtn}
      tabindex="-1"
      onclick={() => (path = !path)}
      aria-expanded={path}
      aria-label="About this message"
      title="About this message: who can read it, where it's kept"
      data-testid="path-word"><Icon name="info" size={14} /></button
    >
  {/if}

  {#if line.state === "failed"}
    <div class="below failed-row" role="alert" data-testid="line-failed">
      <Icon name="failed" size={14} />
      <span class="why">Not sent{line.failure ? `: ${line.failure}` : ""}</span>
      <button class="word-btn" onclick={() => app.retryFailed(line)} data-testid="line-retry">Retry</button>
      <button class="word-btn" onclick={() => app.discardPending(line)} data-testid="line-dismiss">Discard</button>
    </div>
  {/if}

  {#if line.reactions.length > 0 || hint || activity}
    <div class="below">
      {#each line.reactions as r (r.emoji)}
        {@const minePressed = !!myNick && r.nicks.includes(myNick)}
        {@const t = reactionText(r.emoji, r.nicks, myNick)}
        <button
          class="chip"
          class:pressed={minePressed}
          aria-pressed={minePressed}
          aria-label={t.label}
          title={t.label}
          data-testid="reaction"
          onclick={() => react(r.emoji)}
        >
          <span class="emoji" aria-hidden="true">{r.emoji}</span><span class="who" aria-hidden="true">{t.shown}</span>
        </button>
      {/each}
      {#if hint && line.id}
        <button class="thread-link" class:fresh={!!hint.fresh} data-testid="thread-link" onclick={() => onopenthread ? onopenthread(line, "mouse") : app.openThread(buffer, line.id!)}>
          <span class="rule" aria-hidden="true"></span>
          <span class="th-count">{hint.count}</span>{#if hint.rest}<span class="rest">&nbsp;· {hint.rest}</span>{/if}{#if hint.fresh}<span class="new" data-testid="thread-new">&nbsp;· {hint.fresh}</span>{/if}
        </button>
      {/if}
      {#if activity && line.id}
        <button class="activity-link" aria-live="polite" title="Open the thread" data-testid="activity-inline" onclick={() => onopenthread ? onopenthread(line, "mouse") : app.openThread(buffer, line.id!)}>
          {#if !hint}<span class="rule" aria-hidden="true"></span>{/if}{activity}
        </button>
      {/if}
    </div>
  {/if}

  {#if line.id && !editing && line.kind !== "notice"}
    <div class="actions" role="toolbar" aria-label="Message actions" data-testid="line-actions">
      {#if !inThread}
        <button class="act" onclick={reply} data-testid="act-reply">Reply</button>
      {/if}
      <button class="act" bind:this={reactBtn} aria-expanded={picker} onclick={() => (picker ? closePicker() : (picker = true))} data-testid="act-react">React</button>
      {#if line.mine && line.state !== "failed"}
        <button class="act" onclick={startEdit} data-testid="act-edit">Edit</button>
      {/if}
      {#if !line.mine}
        <button class="act" onclick={markUnread} data-testid="act-unread">Mark unread</button>
      {/if}
      {#if line.state === "pending"}
        <button class="act" onclick={() => app.discardPending(line)} data-testid="act-discard">Discard</button>
      {/if}
      <button class="act more" aria-label="More actions" aria-expanded={more} onclick={() => (more = !more)} data-testid="act-more"><Icon name="more" size={14} /></button>
      {#if more}
        <div class="menu" role="menu">
          <button role="menuitem" class="mono" onclick={copyId} data-testid="act-copy-id">Copy id #{shortId(line.id)}</button>
          <button role="menuitem" onclick={() => { more = false; path = true; }} data-testid="act-about">About this message</button>
        </div>
      {/if}
    </div>
  {/if}

  {#if picker}
    <ReactionPicker onpick={react} onclose={closePicker} />
  {/if}
  {#if path && line.id}
    <MessagePath {line} {buffer} anchor={pathBtn ?? root} onclose={() => (path = false)} />
  {/if}
</div>

<style>
  .line {
    position: relative;
    outline: none;
  }
  .nick-btn,
  .reply-mark {
    border: 0;
    padding: 0;
    background: transparent;
    font: inherit;
    cursor: pointer;
  }

  /* ----- Letter (calm P1) ----- */
  .letter {
    padding: 2px 0 2px var(--gutter, 64px);
    font-size: var(--read-size, 14.5px);
    line-height: 1.55;
  }
  .letter.head {
    padding-top: 14px;
  }
  .letter.action {
    padding-top: 12px;
  }
  .letter.notice {
    padding-top: 4px;
    font-size: calc(var(--read-size, 14.5px) - 2px);
  }
  /* The sender's avatar in the gutter beside the run head (SPEC §8.14); continuation lines
     sit under the name, so the run reads as one block (Slack-style). */
  .face {
    position: absolute;
    top: 17px;
    left: max(0px, calc(var(--gutter, 64px) - var(--avatar-size, 36px) - 12px));
    line-height: 0;
  }
  .run-head {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin-bottom: 1px;
  }
  .run-head .nick-btn {
    font-size: 13.5px;
    font-weight: 600;
  }
  .run-head .nick-btn:hover {
    text-decoration: underline;
  }
  .run-head .ts {
    font-size: var(--text-xs, 11px);
    color: var(--fg-muted);
    font-variant-numeric: tabular-nums;
  }
  .gutter {
    position: absolute;
    left: 0;
    width: calc(var(--gutter, 64px) - 16px);
    text-align: right;
    font-size: var(--text-xs, 11px);
    line-height: inherit;
    color: var(--fg-muted);
    font-variant-numeric: tabular-nums;
    opacity: 0;
    transition: opacity var(--dur-quick, 110ms) var(--ease-settle, ease);
  }
  .letter:not(.head) .gutter {
    top: 2px;
  }
  .letter.head .gutter {
    top: 14px;
  }
  .letter.action .gutter {
    top: 12px;
  }
  .letter.head.privmsg .gutter {
    display: none;
  }
  .letter:hover .gutter,
  .letter:focus-visible .gutter,
  .letter.selected .gutter,
  .gutter.always {
    opacity: 1;
  }
  .letter .content {
    max-width: var(--measure, 66ch);
  }

  /* ----- Log (calm P2) ----- */
  .log {
    padding: 1px 16px 1px 16px;
    font-size: var(--msg-size, 13px);
  }
  .main {
    display: grid;
    /* --ts-col: MessageList widens the time column when older lines carry a date. */
    grid-template-columns: var(--ts-col, 3.4em) calc(var(--nick-col) + 1.6em) 1fr auto;
    column-gap: 10px;
    align-items: baseline;
  }
  .log .ts {
    font-size: var(--text-xs, 11px);
    color: var(--fg-muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .log .nick :global(.avatar) {
    margin-right: 0.15em;
    vertical-align: -0.25em;
  }
  .has-file .main {
    align-items: start;
  }
  .has-file.log .ts {
    padding-top: 3px;
  }
  .nick {
    text-align: right;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .marker {
    color: var(--fg-muted);
    font-weight: 400;
  }

  /* ----- shared ----- */
  /* Remote strings are isolated so bidi controls (already stripped by the bridge) or RTL
     text can't reorder the surrounding line. */
  .nick,
  .nick-btn,
  .text,
  .quote b {
    unicode-bidi: isolate;
  }
  .text {
    font-family: var(--font-msg);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--fg);
    min-width: 0;
  }
  .notice .text {
    color: var(--fg-muted);
    font-size: 12.5px;
  }
  .action-text {
    font-style: italic;
  }
  .action-text .nick-btn,
  .action-text b {
    font-style: normal;
    font-weight: 600;
  }
  /* No margin bar for mentions (owner feedback 2026-12-10: bars nested and confused, and in a
     direct conversation every line was "for you"). The nick word is marked instead; the only
     left bar is the selected or focused line's. */
  .reply-mark {
    padding-right: 4px;
    color: var(--fg-muted);
  }
  .reply-mark:hover {
    color: var(--fg);
  }
  .edited {
    color: var(--fg-muted);
    font-size: 11px;
    cursor: help;
  }
  .id {
    position: absolute;
    right: 8px;
    top: 3px;
    font-size: 10.5px;
    color: var(--fg-muted);
  }
  .log .id {
    position: static;
  }
  .quote {
    display: block;
    max-width: 100%;
    min-height: 20px;
    margin: 2px 0 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--fg-muted);
    font-size: 12px;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .log .quote {
    margin-left: calc(var(--ts-col, 3.4em) + var(--nick-col) + 1.6em + 20px);
  }
  .quote:hover {
    color: var(--fg);
  }

  /* states (trust P3, audit U4) */
  .pending .text :global(.md-block),
  .pending .text :global(.md-pre) {
    opacity: 0.62;
  }
  .queued {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    margin-left: 8px;
    color: var(--rain);
    font-size: 12px;
    font-style: normal;
    white-space: nowrap;
    vertical-align: 1px;
  }
  .path-word {
    position: absolute;
    right: 8px;
    bottom: 2px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    color: var(--fg-muted);
    opacity: 0;
    cursor: pointer;
  }
  .path-word:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .line:hover .path-word,
  .line:focus-within .path-word,
  .line.selected .path-word,
  .path-word[aria-expanded="true"] {
    opacity: 1;
  }
  .path-word:focus-visible {
    opacity: 1;
  }
  .failed .text {
    color: var(--fg-dim);
  }
  .below.failed-row {
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--danger);
  }
  .word-btn {
    min-height: 24px;
    padding: 0 6px;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    color: var(--fg);
    font: inherit;
    text-decoration: underline;
    text-decoration-color: var(--border-strong);
    text-underline-offset: 3px;
    cursor: pointer;
  }
  .word-btn:hover {
    background: var(--bg-hover);
  }

  .below {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
    margin: 3px 0 2px;
    font-size: 12px;
  }
  .log .below {
    margin-left: calc(var(--ts-col, 3.4em) + var(--nick-col) + 1.6em + 20px);
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-height: 24px;
    padding: 0 6px 0 4px;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    color: var(--fg-muted);
    font-size: 12px;
  }
  .chip .emoji {
    font-size: 13px;
  }
  .chip:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .chip.pressed .who {
    color: var(--accent);
  }
  .thread-link {
    display: inline-flex;
    align-items: center;
    min-height: 24px;
    padding: 0 6px 0 0;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    color: var(--fg-muted);
    font-size: 12px;
    white-space: nowrap;
  }
  .thread-link .rule {
    width: 14px;
    margin-right: 8px;
    border-top: 1px solid var(--border-strong);
  }
  .thread-link .th-count {
    color: var(--link);
    font-weight: 500;
  }
  .thread-link .new {
    color: var(--accent);
  }
  .thread-link:hover .th-count {
    text-decoration: underline;
  }
  .activity-link {
    display: inline-flex;
    align-items: center;
    min-width: 0;
    min-height: 24px;
    padding: 0 6px 0 0;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    color: var(--fg-muted);
    font-size: 12px;
    font-style: italic;
    opacity: 0.85;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .activity-link .rule {
    flex: none;
    width: 14px;
    margin-right: 8px;
    border-top: 1px solid var(--border-strong);
  }
  .activity-link:hover {
    color: var(--fg);
  }

  /* line actions with words (calm P1, audit A4) */
  .actions {
    position: absolute;
    z-index: 5;
    top: -14px;
    right: 8px;
    display: none;
    padding: 2px;
    border-radius: var(--radius, 7px);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--elev-1);
    font-size: 12px;
    line-height: 1;
  }
  .letter .actions,
  .letter .path-word {
    right: max(8px, calc(100% - var(--gutter, 64px) - var(--measure, 66ch)));
  }
  .line:hover .actions,
  .line:focus-within .actions,
  .line.selected .actions {
    display: flex;
  }
  .act {
    display: inline-flex;
    align-items: center;
    min-height: 24px;
    padding: 0 9px;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    color: var(--fg-dim);
    font: inherit;
  }
  .act + .act {
    box-shadow: -1px 0 0 var(--border);
  }
  .act:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .act.more {
    padding: 0 6px;
  }
  .menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 6;
    display: flex;
    flex-direction: column;
    min-width: 180px;
    padding: 4px;
    border-radius: var(--radius, 7px);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--elev-2);
  }
  .menu button {
    min-height: 26px;
    padding: 0 10px;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    text-align: left;
    font-size: 12px;
  }
  .menu button:hover {
    background: var(--bg-hover);
  }

  /* hover and keyboard selection */
  .log:hover,
  .letter:hover .content {
    background: transparent;
  }
  .log:hover {
    background: var(--bg-hover);
  }
  .line.selected,
  .line:focus-visible {
    background: color-mix(in srgb, var(--accent) 7%, transparent);
    box-shadow: inset 2px 0 0 var(--accent);
  }

  .edit {
    min-width: 0;
  }
  .edit textarea {
    width: 100%;
    font-family: var(--font-msg);
    font-size: inherit;
  }
  .edit-hint {
    display: flex;
    gap: 12px;
    font-size: 11px;
    color: var(--fg-muted);
  }
  .line.editing {
    background: var(--accent-soft);
  }
</style>
