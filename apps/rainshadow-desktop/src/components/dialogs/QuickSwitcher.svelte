<!--
  ⌘K command palette (GUI.md §5): jump to a channel, DM, network or person (→ open a DM),
  join a listed channel, or run a command or app action. `/` narrows to commands, `#` to
  channels, `@` to people. Listing and ranking live in lib/palette.ts, shared in spirit with
  the TUI's Ctrl-K (same catalog, scopes and scores).
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { bufferKey, type BufferRef } from "../../lib/api";
  import { submit, exec } from "../../lib/dispatch";
  import { paletteItems, type Item, type Sources, type Target } from "../../lib/palette";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";

  let { initial = "" }: { initial?: string } = $props();

  const app = useApp();
  // svelte-ignore state_referenced_locally
  let q = $state(initial);
  let sel = $state(0);
  let people = $state<Sources["people"]>([]);
  let listed = $state<Sources["listed"]>([]);
  let list = $state<HTMLUListElement | null>(null);

  /** The buffer commands run in: where the user was when they opened the palette. */
  const here: BufferRef = app.current?.dto.id ?? { kind: "status" };
  const hereNet = here.kind === "status" ? (app.networks[0]?.id ?? null) : here.network;

  onMount(async () => {
    const ps: Sources["people"] = [];
    const ls: Sources["listed"] = [];
    for (const n of app.networks) {
      try {
        for (const m of await app.networkMembers(n.id)) if (!m.is_me) ps.push({ network: n.id, netName: n.name, nick: m.nick });
      } catch {
        // offline or gone: skip
      }
      try {
        for (const c of await app.backend.listChannels(n.id)) {
          // invite-only ones can't be joined from here (core refuses /join)
          if (!c.closed && (c.joined || !c.invite_only)) ls.push({ network: n.id, netName: n.name, name: c.name, topic: c.topic, joined: c.joined });
        }
      } catch {
        // same
      }
    }
    people = ps;
    listed = ls;
  });

  const actions = $derived.by(() => {
    const a: Sources["actions"] = [];
    if (hereNet) {
      a.push({ id: "new_channel", label: "New channel…", hint: "create a #channel" });
      a.push({ id: "directory", label: "Browse channels…", hint: "the network's channel directory" });
      if (app.isOp(hereNet)) a.push({ id: "invite", label: "Invite someone…", hint: "single-use invite link" });
    }
    a.push({ id: "search", label: "Search messages…", hint: "local history (⌘F)" });
    a.push({ id: "create_network", label: "Create a network…", hint: "start a new flock" });
    a.push({ id: "join_network", label: "Join a network…", hint: "with an invite link" });
    a.push({ id: "settings", label: "Settings…", hint: "theme, font, notifications (⌘,)" });
    a.push({ id: "help", label: "Keyboard shortcuts and commands", hint: "/help" });
    return a;
  });

  const items = $derived(
    paletteItems(
      {
        buffers: [
          ...app.order.map((b) => ({
            dto: b.dto,
            mentions: app.mentionsOf(b),
            netName: b.dto.id.kind === "status" ? "" : (app.net(b.dto.id.network)?.name ?? ""),
          })),
          ...app.bufs
            .filter((b) => b.dto.id.kind === "status")
            .map((b) => ({ dto: b.dto, mentions: 0, netName: "" })),
        ],
        people,
        listed,
        actions,
      },
      q,
    ),
  );

  async function act(t: Target) {
    const target = { buffer: here, threadRoot: null };
    switch (t.kind) {
      case "buffer":
        return app.switchTo(t.key);
      case "person": {
        const b = await app.backend.openQuery(t.network, t.nick);
        return app.goTo(b);
      }
      case "join":
        return exec(app, { kind: "join", args: { channel: t.name, closed: false } }, { buffer: { kind: "network", network: t.network }, threadRoot: null });
      case "command": {
        if (!t.run) return app.requestComposer({ text: t.line });
        const err = await submit(app, t.line, target);
        if (err) app.toast(err);
        return;
      }
      case "action":
        switch (t.id) {
          case "new_channel":
          case "directory":
          case "invite":
            return hereNet ? app.open({ kind: t.id, network: hereNet }) : undefined;
          case "search":
          case "create_network":
          case "join_network":
          case "settings":
          case "help":
            return app.open({ kind: t.id });
        }
    }
  }

  async function choose(it: Item | undefined) {
    if (!it) return;
    app.close();
    try {
      await act(it.target);
    } catch (e) {
      app.toast(errText(e));
    }
  }

  /** Follow the pointer only when it really moves: the list re-rendering under a resting
   *  pointer fires mousemove too, which would steal the keyboard selection mid-typing. */
  function hover(e: MouseEvent, i: number) {
    if (e.movementX !== 0 || e.movementY !== 0) sel = i;
  }

  function move(d: number) {
    if (items.length === 0) return;
    sel = (sel + d + items.length) % items.length;
    list?.querySelector(`#sw-${sel}`)?.scrollIntoView({ block: "nearest" });
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "ArrowDown" || (e.key === "Tab" && !e.shiftKey) || (e.ctrlKey && e.key === "n")) {
      e.preventDefault();
      move(1);
    } else if (e.key === "ArrowUp" || (e.key === "Tab" && e.shiftKey) || (e.ctrlKey && e.key === "p")) {
      e.preventDefault();
      move(-1);
    } else if (e.key === "Enter") {
      e.preventDefault();
      void choose(items[sel]);
    } else if (e.key === "Escape" || (e.key === "Backspace" && q === "")) {
      e.preventDefault();
      e.stopPropagation();
      app.close();
    }
  }

  function focus(el: HTMLInputElement) {
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && app.close()}>
  <div class="box" role="dialog" aria-modal="true" aria-label="Command palette" data-testid="switcher">
    <input
      class="q"
      placeholder="Jump to a channel, DM or person, or type / for commands…"
      bind:value={q}
      oninput={() => (sel = 0)}
      {onkeydown}
      aria-controls="switcher-list"
      aria-activedescendant={items[sel] ? `sw-${sel}` : undefined}
      data-testid="switcher-input"
      {@attach focus}
    />
    <ul id="switcher-list" role="listbox" bind:this={list}>
      {#each items as it, i (it.key)}
        <li id="sw-{i}" role="option" aria-selected={i === sel} class:sel={i === sel}>
          <button tabindex="-1" onmousemove={(e) => hover(e, i)} onclick={() => choose(it)} data-testid="palette-item">
            <span class="glyph" aria-hidden="true">{it.glyph}</span>
            <span class="label" class:cmd={it.glyph === "/"}>{it.label}</span>
            <span class="hint">{it.hint}</span>
            {#if it.mentions > 0}<span class="badge mention">{it.mentions}</span>{:else if it.unread > 0}<span class="badge">{it.unread}</span>{/if}
          </button>
        </li>
      {:else}
        <li class="none dim">nothing matches “{q}”</li>
      {/each}
    </ul>
    <div class="foot dim">
      <span><kbd>↑</kbd><kbd>↓</kbd> move · <kbd>↩</kbd> open · <kbd>esc</kbd> close</span>
      <span><kbd>/</kbd> commands · <kbd>#</kbd> channels · <kbd>@</kbd> people</span>
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 60;
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding-top: calc(var(--titlebar-h) + 72px);
    background: rgba(5, 7, 16, 0.45);
  }
  .box {
    width: 600px;
    max-width: calc(100vw - 32px);
    max-height: 60vh;
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--shadow);
    overflow: hidden;
  }
  .q {
    height: 48px;
    padding: 0 16px;
    border: 0;
    border-bottom: 1px solid var(--border);
    background: transparent;
    font-size: 15px;
  }
  .q:focus-visible {
    box-shadow: none;
  }
  ul {
    margin: 0;
    padding: 6px;
    list-style: none;
    overflow-y: auto;
  }
  li button {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    text-align: left;
  }
  li.sel button {
    background: var(--accent);
    color: var(--accent-fg);
  }
  li.sel .hint,
  li.sel .glyph {
    color: inherit;
    opacity: 0.8;
  }
  /* On the accent-filled row the normal badge (bg-active on accent) was unreadable:
     invert it so it keeps full contrast in both themes. */
  li.sel .badge {
    background: var(--accent-fg);
    color: var(--accent);
    font-weight: 700;
  }
  .glyph {
    width: 16px;
    flex: none;
    text-align: center;
    color: var(--fg-faint);
    font-size: 12px;
  }
  .label {
    font-weight: 600;
    white-space: nowrap;
  }
  .label.cmd {
    font-family: var(--font-mono);
    font-size: 12.5px;
  }
  .hint {
    flex: 1;
    min-width: 0;
    color: var(--fg-faint);
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .badge {
    min-width: 18px;
    padding: 0 5px;
    border-radius: 8px;
    font-size: 10.5px;
    text-align: center;
    background: var(--bg-active);
  }
  .badge.mention {
    background: var(--mention);
    color: var(--ink);
    font-weight: 700;
  }
  .none {
    padding: 12px;
  }
  .foot {
    display: flex;
    justify-content: space-between;
    padding: 6px 12px;
    font-size: 11px;
    border-top: 1px solid var(--border);
  }
</style>
