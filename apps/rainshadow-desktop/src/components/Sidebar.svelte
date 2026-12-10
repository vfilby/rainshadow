<!-- Sidebar (GUI.md §3): networks; under each, its #channels (ungrouped first, then each
     shared group under a foldable header) and its direct messages as separate sections;
     badges, pending joins. -->
<script lang="ts">
  import { bufferKey } from "../lib/api";
  import { errText, type BufView } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";

  const app = useApp();
  let menuFor = $state<string | null>(null);

  const offline = $derived(Object.entries(app.serverStatus).filter(([, s]) => !s.reachable));

  function select(b: BufView) {
    void app.switchTo(bufferKey(b.dto.id));
  }

  function onWindowClick(e: MouseEvent) {
    if (menuFor && !(e.target as HTMLElement).closest(".net-menu, .net-more")) menuFor = null;
  }

  async function cancelJoin(id: string) {
    try {
      await app.backend.cancelJoin(id);
      await app.refreshPending();
    } catch (e) {
      app.toast(errText(e));
    }
  }

  function age(ms: number): string {
    const s = Math.max(0, Math.round((Date.now() - ms) / 1000));
    if (s < 60) return "just now";
    if (s < 3600) return `${Math.round(s / 60)} min`;
    return `${Math.round(s / 3600)} h`;
  }
</script>

<svelte:window onclick={onWindowClick} />

{#snippet row(b: BufView, indent: boolean)}
  {@const k = bufferKey(b.dto.id)}
  {@const mentions = app.mentionsOf(b)}
  {@const unread = b.dto.unread}
  <button
    class="row"
    class:indent
    class:active={k === app.currentKey}
    class:unread={unread > 0}
    aria-current={k === app.currentKey ? "page" : undefined}
    data-testid="buf-{b.dto.title}"
    onclick={() => select(b)}
  >
    {#if b.dto.id.kind === "channel"}
      <span class="glyph" aria-hidden="true">{b.dto.closed ? "🔒" : "#"}</span>
      <span class="title">{b.dto.title.replace(/^#/, "")}</span>
      {#if b.dto.closed}<span class="sr-only">closed channel</span>{/if}
      {#if b.dto.invite_only}
        <span class="inv" title="invite-only: listed, but only members can add people" data-testid="invite-only-{b.dto.title}"
          >✉︎<span class="sr-only">invite-only channel</span></span
        >
      {/if}
    {:else if b.dto.id.kind === "query"}
      <span class="glyph at" aria-hidden="true">●</span>
      <span class="title">{b.dto.title}</span>
    {:else}
      <span class="title">{b.dto.title}</span>
    {/if}
    {#if mentions > 0}
      <span class="badge mention" aria-label="{mentions} mentions">{mentions}</span>
    {:else if unread > 0 && b.dto.id.kind !== "network"}
      <span class="badge" aria-label="{unread} unread">{unread}</span>
    {/if}
  </button>
{/snippet}

<nav class="sidebar" aria-label="Networks and channels">
  <div class="top" data-tauri-drag-region>
    <button class="switcher" onclick={() => app.open({ kind: "switcher" })} aria-label="Command palette" data-testid="open-switcher">
      <span>Jump to or run…</span><kbd>⌘K</kbd>
    </button>
  </div>

  <div class="list scroll">
    {#each app.sidebar as s (s.net.id)}
      {@const status = app.serverStatus[s.net.server_url]}
      <section class="net" aria-label="Network {s.net.name}">
        <div class="net-head" class:active={s.netBuf && bufferKey(s.netBuf.dto.id) === app.currentKey}>
          <button
            class="net-name"
            data-testid="net-{s.net.name}"
            onclick={() => s.netBuf && select(s.netBuf)}
            aria-current={s.netBuf && bufferKey(s.netBuf.dto.id) === app.currentKey ? "page" : undefined}
          >
            <span>{s.net.name}</span>
            {#if s.net.i_am_op}<span class="op" title="you are an op">@</span>{/if}
            {#if status && !status.reachable}<span class="offline-dot" title="server unreachable"></span>{/if}
          </button>
          <span class="net-actions">
            <button
              class="icon-btn"
              aria-label="New channel in {s.net.name}"
              title="New channel"
              onclick={() => app.open({ kind: "new_channel", network: s.net.id })}>+</button
            >
            <button
              class="icon-btn net-more"
              aria-label="More for {s.net.name}"
              aria-haspopup="menu"
              aria-expanded={menuFor === s.net.id}
              onclick={() => (menuFor = menuFor === s.net.id ? null : s.net.id)}>⋯</button
            >
          </span>
          {#if menuFor === s.net.id}
            <div class="net-menu" role="menu">
              {#if s.net.i_am_op}
                <button role="menuitem" onclick={() => { menuFor = null; app.open({ kind: "invite", network: s.net.id }); }}>Invite someone…</button>
              {/if}
              <button role="menuitem" onclick={() => { menuFor = null; app.open({ kind: "new_channel", network: s.net.id }); }}>New channel…</button>
              <button role="menuitem" onclick={() => { menuFor = null; app.open({ kind: "directory", network: s.net.id }); }}>Browse channels…</button>
              <button
                role="menuitem"
                onclick={() => {
                  menuFor = null;
                  if (s.netBuf) select(s.netBuf);
                  app.requestComposer({ text: "/nick " });
                }}>Change nick…</button
              >
              <hr />
              <button role="menuitem" class="danger" onclick={() => { menuFor = null; app.open({ kind: "leave_network", network: s.net.id }); }}>Leave network…</button>
            </div>
          {/if}
        </div>
        {#if s.channels.length > 0}
          <div class="sub" data-testid="sub-channels-{s.net.name}">
            <span>Channels</span>
            <button
              class="icon-btn sub-add"
              aria-label="Join or create a channel in {s.net.name}"
              title="Join or create a channel"
              onclick={() => app.open({ kind: "new_channel", network: s.net.id })}>+</button
            >
          </div>
        {/if}
        {#each s.groups as g (g.key ?? "")}
          {@const folded = app.groupCollapsed(g.key)}
          {#if g.key !== null}
            {@const unread = g.channels.reduce((n, b) => n + b.dto.unread, 0)}
            {@const mentions = g.channels.reduce((n, b) => n + app.mentionsOf(b), 0)}
            {@const key = g.key}
            <button
              class="group"
              class:unread={folded && unread > 0}
              aria-expanded={!folded}
              data-testid="group-{s.net.name}-{g.name}"
              title={folded ? "Show channels" : "Fold this group"}
              onclick={() => app.toggleGroup(key)}
            >
              <span class="caret" aria-hidden="true">{folded ? "▸" : "▾"}</span>
              <span class="title">{g.name}</span>
              {#if folded && mentions > 0}
                <span class="badge mention" aria-label="{mentions} mentions">{mentions}</span>
              {:else if folded && unread > 0}
                <span class="badge" aria-label="{unread} unread">{unread}</span>
              {/if}
            </button>
          {/if}
          {#each g.channels as b (bufferKey(b.dto.id))}
            <!-- a folded group still shows the channel you're in -->
            {#if !folded || bufferKey(b.dto.id) === app.currentKey}
              {@render row(b, true)}
            {/if}
          {/each}
        {/each}
        <div class="sub" data-testid="sub-dms-{s.net.name}">
          <span>Direct messages</span>
          <button
            class="icon-btn sub-add"
            aria-label="New direct message"
            title="New direct message"
            onclick={() => app.open({ kind: "switcher", value: "@" })}>+</button
          >
        </div>
        {#each s.queries as b (bufferKey(b.dto.id))}
          {@render row(b, true)}
        {:else}
          <button class="row indent empty" onclick={() => app.open({ kind: "switcher", value: "@" })}>
            <span class="glyph" aria-hidden="true">＋</span><span class="title">message someone…</span>
          </button>
        {/each}
      </section>
    {/each}

    {#if app.pending.length > 0}
      <section class="pending" aria-label="Joins waiting for an inviter">
        <h3>Waiting for inviter</h3>
        {#each app.pending as p (p.id)}
          <div class="pj" data-testid="pending-join">
            <div class="pj-main">
              <span class="spinner" aria-hidden="true"></span>
              <span><b>{p.nick}</b> on {p.server_url.replace(/^https?:\/\//, "")}</span>
            </div>
            <div class="pj-fp mono" title="inviter fingerprint">{p.inviter_fingerprint}</div>
            <div class="pj-foot">
              <span class="dim">{age(p.since_ms)}</span>
              <button class="link" onclick={() => cancelJoin(p.id)}>Cancel</button>
            </div>
          </div>
        {/each}
      </section>
    {/if}
  </div>

  <div class="bottom">
    <button class="btn ghost add" onclick={() => app.open({ kind: "create_network" })} data-testid="add-network">＋ Network</button>
    <span class="grow"></span>
    {#if offline.length > 0}
      <span class="conn bad" role="status" data-testid="offline" title={offline.map(([u]) => u).join(", ")}>offline</span>
    {:else if Object.keys(app.serverStatus).length > 0}
      <span class="conn ok" role="status" title="servers reachable">●</span>
    {/if}
    <button class="icon-btn" aria-label="Settings" title="Settings (⌘,)" onclick={() => app.open({ kind: "settings" })} data-testid="open-settings">⚙</button>
  </div>
</nav>

<style>
  .sidebar {
    width: var(--sidebar-w);
    flex: none;
    display: flex;
    flex-direction: column;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--border);
    min-height: 0;
  }
  .top {
    padding: calc(var(--titlebar-h) + 10px) 10px 8px;
  }
  :global(:root.tauri) .top {
    padding-left: 10px;
  }
  .switcher {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 28px;
    padding: 0 8px 0 10px;
    border-radius: var(--radius);
    border: 1px solid var(--border);
    background: var(--bg-sunk);
    color: var(--fg-faint);
    text-align: left;
  }
  .switcher:hover {
    border-color: var(--border-strong);
    color: var(--fg-dim);
  }
  .list {
    flex: 1;
    min-height: 0;
    padding: 4px 6px 12px;
  }
  .net {
    margin-top: 10px;
  }
  .net-head {
    position: relative;
    display: flex;
    align-items: center;
    border-radius: 6px;
  }
  .net-head.active {
    background: var(--bg-active);
  }
  .net-name {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    height: 26px;
    padding: 0 8px;
    border: 0;
    background: transparent;
    text-align: left;
    font-size: 11.5px;
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-dim);
  }
  .net-name span:first-child {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .net-name:hover {
    color: var(--fg);
  }
  .op {
    color: var(--accent);
    font-family: var(--font-mono);
  }
  .offline-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--danger);
  }
  .net-actions {
    display: flex;
    opacity: 0;
    transition: opacity 0.1s;
  }
  .net-head:hover .net-actions,
  .net-head:focus-within .net-actions {
    opacity: 1;
  }
  .net-menu {
    position: absolute;
    z-index: 20;
    top: 28px;
    right: 0;
    min-width: 180px;
    padding: 5px;
    display: flex;
    flex-direction: column;
    background: var(--bg-raised);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    box-shadow: var(--shadow);
  }
  .net-menu button {
    text-align: left;
    padding: 5px 10px;
    border: 0;
    border-radius: 5px;
    background: transparent;
  }
  .net-menu button:hover {
    background: var(--accent);
    color: var(--accent-fg);
  }
  .net-menu .danger {
    color: var(--danger);
  }
  .net-menu hr {
    width: 100%;
    border: 0;
    border-top: 1px solid var(--border);
    margin: 4px 0;
  }
  .sub {
    display: flex;
    align-items: center;
    height: 22px;
    margin-top: 6px;
    padding: 0 4px 0 12px;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.03em;
    color: var(--fg-faint);
  }
  .sub span {
    flex: 1;
  }
  .sub-add {
    opacity: 0;
    transition: opacity 0.1s;
  }
  .sub:hover .sub-add,
  .sub:focus-within .sub-add {
    opacity: 1;
  }
  .group {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    margin-top: 4px;
    padding: 0 8px 0 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    text-align: left;
    font-size: 11px;
    font-weight: 600;
    color: var(--fg-faint);
  }
  .group:hover {
    background: var(--bg-hover);
    color: var(--fg-dim);
  }
  .group.unread {
    color: var(--fg-dim);
  }
  .caret {
    width: 10px;
    flex: none;
    font-size: 9px;
    text-align: center;
  }
  .inv {
    flex: none;
    font-size: 10px;
    color: var(--fg-faint);
  }
  .row.empty {
    color: var(--fg-faint);
    font-style: italic;
  }
  .row {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 8px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--fg-dim);
    text-align: left;
  }
  .row.indent {
    padding-left: 12px;
  }
  .row:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .row.active {
    background: var(--bg-active);
    color: var(--fg-strong);
  }
  .row.unread {
    color: var(--fg-strong);
    font-weight: 650;
  }
  .glyph {
    width: 14px;
    flex: none;
    text-align: center;
    color: var(--fg-faint);
    font-size: 12px;
  }
  .glyph.at {
    font-size: 7px;
    color: var(--ok);
  }
  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .badge {
    min-width: 18px;
    height: 16px;
    padding: 0 5px;
    border-radius: 8px;
    font-size: 10.5px;
    font-weight: 700;
    line-height: 16px;
    text-align: center;
    background: var(--bg-active);
    color: var(--fg-dim);
  }
  .badge.mention {
    background: var(--mention);
    color: var(--ink);
  }
  .pending {
    margin: 16px 4px 0;
  }
  .pending h3 {
    margin: 0 4px 6px;
    font-size: 11px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--fg-faint);
  }
  .pj {
    padding: 8px 10px;
    border-radius: var(--radius);
    border: 1px dashed var(--border-strong);
    font-size: 12px;
  }
  .pj-main {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .pj-fp {
    margin-top: 4px;
    font-size: 10.5px;
    color: var(--fg-dim);
    word-break: break-all;
  }
  .pj-foot {
    margin-top: 4px;
    display: flex;
    justify-content: space-between;
  }
  .link {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
  }
  .spinner {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    border: 2px solid var(--border-strong);
    border-top-color: var(--accent);
    animation: spin 0.9s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .bottom {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 10px;
    border-top: 1px solid var(--border);
  }
  .grow {
    flex: 1;
  }
  .add {
    padding: 0 8px;
    color: var(--fg-dim);
  }
  .conn {
    font-size: 11px;
  }
  .conn.ok {
    color: var(--ok);
    font-size: 9px;
  }
  .conn.bad {
    color: var(--danger);
    font-weight: 600;
  }
</style>
