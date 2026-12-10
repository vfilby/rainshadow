<!-- Title / topic bar (GUI.md §3): buffer title, editable topic, member count, toggles. -->
<script lang="ts">
  import { bufferKey } from "../lib/api";
  import { errText } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import Markdown from "./Markdown.svelte";

  const app = useApp();
  const v = $derived(app.current);
  const id = $derived(v?.dto.id);
  const net = $derived(id && id.kind !== "status" ? app.net(id.network) : undefined);
  const memberCount = $derived(id ? (app.members[bufferKey(id)]?.length ?? null) : null);

  let editing = $state(false);
  let draft = $state("");
  let topicError = $state<string | null>(null);

  function startEdit() {
    if (id?.kind !== "channel") return;
    draft = v?.dto.topic ?? "";
    topicError = null;
    editing = true;
  }

  async function saveTopic() {
    if (id?.kind !== "channel") return;
    try {
      await app.backend.setTopic(id, draft.trim());
      editing = false;
    } catch (e) {
      topicError = errText(e);
    }
  }

  function focusOnMount(el: HTMLElement) {
    el.focus();
  }
</script>

<header class="topbar" data-tauri-drag-region>
  <div class="ident" data-tauri-drag-region>
    {#if !id || id.kind === "status"}
      <h1>status</h1>
      <span class="topic dim">global notices and errors</span>
    {:else if id.kind === "network"}
      <h1 data-testid="buffer-title">{v?.dto.title}</h1>
      {#if net}
        <span class="topic">
          you are <b>{net.i_am_op ? "@" : ""}{net.my_nick}</b>
          <span class="fp mono" title="your fingerprint in this network">{net.my_fingerprint}</span>
        </span>
      {/if}
    {:else}
      <h1 data-testid="buffer-title">
        {#if id.kind === "channel" && v?.dto.closed}<span class="lock" title="closed channel: not listed in the directory; members invite others">🔒</span>{/if}{v?.dto.title}{#if id.kind === "channel" && v?.dto.invite_only}<span
            class="inv"
            title="invite-only: listed in the directory, but only members can add people"
            data-testid="title-invite-only">✉︎</span
          >{/if}
      </h1>
      {#if id.kind === "channel"}
        {#if editing}
          <form class="topic-edit" onsubmit={(e) => { e.preventDefault(); void saveTopic(); }}>
            <input
              class="input"
              aria-label="Channel topic"
              bind:value={draft}
              onkeydown={(e) => { if (e.key === "Escape") { e.stopPropagation(); editing = false; } }}
              {@attach focusOnMount}
            />
            <button class="btn primary" type="submit">Set</button>
            {#if topicError}<span class="error-text">{topicError}</span>{/if}
          </form>
        {:else}
          <button class="topic as-btn" title="Click to change the topic" onclick={startEdit} data-testid="topic">
            {#if v?.dto.topic}<Markdown text={v.dto.topic} inline />{:else}<span class="faint">set a topic…</span>{/if}
          </button>
        {/if}
      {:else}
        <span class="topic dim">query · end-to-end encrypted like everything else</span>
      {/if}
    {/if}
  </div>
  <div class="tools">
    {#if id && id.kind !== "status"}
      <button class="icon-btn" aria-label="Search (⌘F)" title="Search (⌘F)" onclick={() => app.open({ kind: "search" })} data-testid="open-search">⌕</button>
      {#if id.kind === "channel"}
        {@const chan = id}
        <button
          class="icon-btn"
          aria-label="Invite someone to {v?.dto.title}"
          title="Invite to {v?.dto.title}"
          onclick={() => app.open({ kind: "invite_to_channel", channel: chan })}
          data-testid="invite-to-channel">＋</button
        >
        <button
          class="icon-btn"
          aria-label="Channel settings for {v?.dto.title}"
          title="Channel settings: name, who can join, group"
          onclick={() => app.open({ kind: "channel_settings", channel: chan })}
          data-testid="channel-settings">⚙</button
        >
      {/if}
      {#if net?.i_am_op}
        <button class="icon-btn" aria-label="Invite to network (⌘I)" title="Invite to {net.name} (⌘I)" onclick={() => app.open({ kind: "invite", network: net.id })}>✉</button>
      {/if}
      {#if app.settings.dev_mode}
        <button
          class="dev mono"
          aria-label="Dev panel"
          title="Dev panel: IDs, epochs, mailboxes (/dev)"
          onclick={() => app.open({ kind: "dev", network: id.network })}
          data-testid="open-dev">dev</button
        >
      {/if}
      <button
        class="members"
        class:on={app.showNicklist}
        aria-pressed={app.showNicklist}
        aria-label="Toggle member list (⌘⇧L)"
        title="Member list (⌘⇧L)"
        onclick={() => (app.showNicklist = !app.showNicklist)}
      >
        <span aria-hidden="true">👥</span>
        {#if memberCount !== null}<span data-testid="member-count">{memberCount}</span>{/if}
      </button>
    {/if}
  </div>
</header>

<style>
  .topbar {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 46px;
    padding: var(--titlebar-h) 12px 0 16px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-chat);
  }
  .ident {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 12px;
    padding: 10px 0;
  }
  h1 {
    margin: 0;
    font-size: 14px;
    font-weight: 700;
    color: var(--fg-strong);
    white-space: nowrap;
  }
  .lock {
    font-size: 11px;
    margin-right: 4px;
  }
  .inv {
    margin-left: 6px;
    font-size: 11px;
    font-weight: 400;
    color: var(--fg-faint);
  }
  .topic {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--fg-dim);
  }
  .as-btn {
    border: 0;
    background: transparent;
    padding: 2px 6px;
    margin-left: -6px;
    border-radius: 5px;
    text-align: left;
  }
  .as-btn:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .faint {
    color: var(--fg-faint);
    font-style: italic;
  }
  .fp {
    margin-left: 8px;
    font-size: 11px;
    color: var(--fg-faint);
  }
  .topic-edit {
    flex: 1;
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .topic-edit .input {
    flex: 1;
    height: 26px;
  }
  .topic-edit .btn {
    height: 26px;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .dev {
    height: 22px;
    padding: 0 6px;
    border-radius: 5px;
    border: 1px solid var(--border-strong);
    background: transparent;
    color: var(--fg-dim);
    font-size: 11px;
  }
  .dev:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .members {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 8px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--fg-dim);
    font-size: 12px;
  }
  .members:hover {
    background: var(--bg-hover);
  }
  .members.on {
    border-color: var(--border-strong);
  }
</style>
