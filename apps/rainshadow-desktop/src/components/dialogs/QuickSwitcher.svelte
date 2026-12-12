<!--
  ⌘K: jump to or run anything (GUI.md §5; keys P5; nav P9). Results on the left, details for
  the highlighted one on the right: for a command its signature, examples with real nicks, and
  the catalog's effect rows (who sees what, what the server sees, undo; C19), plus the terminal
  equivalent. Key hints on rows, recents, digits jump to a buffer (`12↩`), "Search messages for
  …" searches this Mac's history only. `/` commands · `#` channels · `@` people. Listing and
  ranking live in lib/palette.ts, shared in spirit with the TUI's Ctrl-K.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { bufferKey, type BufferRef, type CommandEffectDto } from "../../lib/api";
  import { submit, exec } from "../../lib/dispatch";
  import { nickColorVar } from "../../lib/format";
  import { addRecent, paletteItems, type Item, type Section, type Sources, type Target } from "../../lib/palette";
  // `here` is a local name in this file (the current buffer), so the platform helper is `thisDevice`.
  import { here as thisDevice, isMac, keys } from "../../lib/platform";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Icon from "../Icon.svelte";
  import type { IconName } from "../Icon.svelte";

  let { initial = "" }: { initial?: string } = $props();

  const RECENTS_KEY = "rainshadow.palette-recents.v1";
  const app = useApp();
  const shell = app.shell;
  // svelte-ignore state_referenced_locally
  let q = $state(initial);
  let sel = $state(0);
  let people = $state<Sources["people"]>([]);
  let listed = $state<Sources["listed"]>([]);
  let recents = $state<NonNullable<Sources["recents"]>>(loadRecents());
  let list = $state<HTMLUListElement | null>(null);
  let fxRows = $state<CommandEffectDto | null>(null);

  /** The buffer commands run in: where the user was when they opened the palette. */
  const here: BufferRef = app.current?.dto.id ?? { kind: "status" };
  const hereNet = here.kind === "status" ? (app.networks[0]?.id ?? null) : here.network;
  const hereTitle = app.current?.dto.title ?? null;
  // Examples use a real nick: someone on this network who isn't here yet, else anyone here.
  const sampleNick = $derived.by(() => {
    const inHere = app.members[bufferKey(here)] ?? [];
    const outside = people.find((p) => p.network === hereNet && !inHere.some((m) => m.nick === p.nick));
    return outside?.nick ?? inHere.find((m) => !m.is_me)?.nick ?? "granny";
  });

  function loadRecents(): NonNullable<Sources["recents"]> {
    try {
      return JSON.parse(localStorage.getItem(RECENTS_KEY) ?? "[]");
    } catch {
      return [];
    }
  }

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
    a.push({ id: "catch_up", label: "Catch-up", hint: "what happened, what needs you" });
    if (hereNet) {
      a.push({ id: "new_channel", label: "New channel…", hint: "create a #channel" });
      a.push({ id: "directory", label: "Browse channels…", hint: "the network's channel directory" });
      if (app.isOp(hereNet)) a.push({ id: "invite", label: "Invite someone…", hint: "single-use invite link" });
      a.push({ id: "privacy", label: "What the server sees", hint: "and what it never sees" });
    }
    a.push({ id: "search", label: "Search messages…", hint: `${thisDevice()}'s history` });
    a.push({ id: "create_network", label: "Create a network…", hint: "with a creation link" });
    a.push({ id: "join_network", label: "Join a network…", hint: "with an invite link" });
    a.push({ id: "settings", label: "Settings…", hint: "theme, layout, notifications" });
    a.push({ id: "help", label: "Keyboard shortcuts", hint: "the keys sheet" });
    return a;
  });

  const nums = $derived(new Map(shell.numbered.map((b, i) => [bufferKey(b.dto.id), i + 1])));
  const items = $derived(
    paletteItems(
      {
        buffers: [
          ...shell.numbered.map((b) => ({
            dto: b.dto,
            mentions: b.dto.for_you,
            netName: b.dto.id.kind === "status" ? "" : (app.net(b.dto.id.network)?.name ?? ""),
            num: nums.get(bufferKey(b.dto.id)),
          })),
          ...app.order
            .filter((b) => b.dto.id.kind === "network")
            .map((b) => ({ dto: b.dto, mentions: 0, netName: "" })),
          ...app.bufs.filter((b) => b.dto.id.kind === "status").map((b) => ({ dto: b.dto, mentions: 0, netName: "" })),
        ],
        people,
        listed,
        actions,
        recents,
      },
      q,
    ),
  );
  const cur = $derived(items[sel]);

  const SECTION: Record<Section, string> = {
    jump: "go to",
    buffers: "buffers",
    directory: "join",
    people: "people",
    recent: "you ran recently",
    app: "app",
    commands: "commands",
    search: "search",
  };

  // Effect rows for the highlighted command (C19), filled with real names.
  $effect(() => {
    const c = cur?.cmd;
    fxRows = null;
    if (!c) return;
    const vars: Array<[string, string]> = [
      ["nick", sampleNick],
      ["chan", here.kind === "channel" && hereTitle ? hereTitle : "#general"],
      ["here", hereTitle ?? "here"],
      ["network", app.net(hereNet)?.name ?? "the network"],
    ];
    const name = c.name;
    app.backend
      .commandEffect(name, vars)
      .then((fx) => {
        if (cur?.cmd?.name === name) fxRows = fx;
      })
      .catch(() => {});
  });

  function example(c: NonNullable<Item["cmd"]>): string {
    return c.usage
      .split(" · ")[0]!
      .replace(/<nick(\|#chan)?>/, sampleNick)
      .replace(/\[#chan\]|<#chan>|#chan/, here.kind === "channel" && hereTitle ? hereTitle : "#general")
      .replace(/<text>|\[reason\]/, "click")
      .replace(/\s*\[[^\]]*\]/g, "");
  }

  function remember(line: string) {
    recents = addRecent(recents, line);
    try {
      localStorage.setItem(RECENTS_KEY, JSON.stringify(recents));
    } catch {
      // ignore
    }
  }

  async function act(t: Target) {
    const target = { buffer: here, threadRoot: null };
    switch (t.kind) {
      case "buffer":
        return shell.go(t.key);
      case "person": {
        const b = await app.backend.openQuery(t.network, t.nick);
        return app.goTo(b);
      }
      case "join":
        return exec(app, { kind: "join", args: { channel: t.name, closed: false } }, { buffer: { kind: "network", network: t.network }, threadRoot: null });
      case "search":
        return app.open({ kind: "search", scope: "all", value: t.query });
      case "command": {
        if (!t.run) return app.requestComposer({ text: t.line });
        remember(t.line);
        const err = await submit(app, t.line, target);
        if (err) app.toast(err);
        return;
      }
      case "action":
        switch (t.id) {
          case "catch_up":
            return shell.showCatchUp();
          case "new_channel":
          case "directory":
          case "invite":
          case "privacy":
            return hereNet ? app.open({ kind: t.id, network: hereNet }) : undefined;
          case "search":
            return app.open({ kind: "search", scope: "all" });
          case "help":
            return app.open({ kind: "keys" });
          case "create_network":
          case "join_network":
          case "settings":
            return app.open({ kind: t.id });
        }
    }
  }

  async function choose(it: Item | undefined, complete = false) {
    if (!it) return;
    app.close();
    try {
      if (complete && it.target.kind === "command") {
        // ⇥: into the composer with the first argument completed
        const line = it.target.line.trimEnd();
        return app.requestComposer({ text: it.cmd?.args === "none" ? line : `${line} ${it.cmd?.usage.includes("<nick") ? sampleNick : ""}`.trimEnd() + " " });
      }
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
    // Ctrl-N / Ctrl-P walk the list on a Mac (Emacs habit); on Windows and Linux Ctrl+N is
    // the New Network accelerator, so only the arrows move there.
    const emacs = isMac() && e.ctrlKey && !e.metaKey && !e.altKey;
    if (e.key === "ArrowDown" || (emacs && e.key === "n")) {
      e.preventDefault();
      move(1);
    } else if (e.key === "ArrowUp" || (emacs && e.key === "p")) {
      e.preventDefault();
      move(-1);
    } else if (e.key === "Tab" && !e.shiftKey && cur?.target.kind === "command") {
      e.preventDefault();
      void choose(cur, true);
    } else if (e.key === "Tab") {
      e.preventDefault();
      move(e.shiftKey ? -1 : 1);
    } else if (e.key === "Enter") {
      e.preventDefault();
      void choose(cur);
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

  const scopeChip = $derived(q.startsWith("/") ? "/ commands" : q.startsWith("#") ? "# channels" : q.startsWith("@") ? "@ people" : null);
</script>

{#snippet rowIcon(it: Item)}
  {#if it.icon}
    <Icon name={it.icon as IconName} size={14} label={it.icon === "lock" ? "secret channel" : undefined} />
  {:else}
    <span class="ty">{it.glyph === "@" ? "" : it.glyph}</span>
  {/if}
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && app.close()}>
  <div class="box" role="dialog" aria-modal="true" aria-label="Jump to or run" data-testid="switcher">
    <div class="qrow">
      {#if scopeChip}<span class="chip">{scopeChip}</span>{/if}
      <input
        class="q"
        placeholder="Jump to a buffer, person or number, or type / for commands…"
        bind:value={q}
        oninput={() => (sel = 0)}
        {onkeydown}
        role="combobox"
        aria-expanded="true"
        aria-controls="switcher-list"
        aria-autocomplete="list"
        aria-activedescendant={cur ? `sw-${sel}` : undefined}
        data-testid="switcher-input"
        {@attach focus}
      />
    </div>
    <div class="panes">
      <ul id="switcher-list" role="listbox" bind:this={list} aria-label="Results">
        {#each items as it, i (it.key)}
          {#if items.findIndex((x) => x.section === it.section) === i}
            <li class="sec" role="presentation">{SECTION[it.section]}</li>
          {/if}
          <li id="sw-{i}" role="option" aria-selected={i === sel} class:sel={i === sel}>
            <button tabindex="-1" onmousemove={(e) => hover(e, i)} onclick={() => choose(it)} data-testid="palette-item" style:--network-color={it.network ? shell.netColor(it.network) : undefined}>
              <span class="num">{it.num ?? ""}</span>
              <span class="ic">{@render rowIcon(it)}</span>
              <span
                class="label"
                class:cmd={it.section === "commands" || it.section === "recent"}
                style:color={it.target.kind === "person" || (it.target.kind === "buffer" && it.glyph === "@") ? nickColorVar(it.label) : undefined}>{it.label}</span
              >
              <span class="hint">{it.hint}</span>
              {#if it.mentions > 0}<span class="count">{it.mentions}</span>{:else if it.unread > 0}<span class="dot" aria-label="unread"></span>{/if}
              {#if it.kbd}<kbd>{keys(it.kbd)}</kbd>{/if}
            </button>
          </li>
        {:else}
          <li class="none muted">Nothing matches “{q}”. Commands start with <kbd>/</kbd>.</li>
        {/each}
      </ul>
      <aside class="detail" aria-live="polite" data-testid="palette-detail">
        {#if cur?.cmd}
          {@const c = cur.cmd}
          <h2 class="mono">/{c.name}</h2>
          <p class="what">{c.what}</p>
          <div class="pills">
            {#each c.usage.split(" · ")[0]!.split(" ").slice(c.name.split(" ").length) as a, i (i)}
              <span class="pill" class:opt={a.startsWith("[")}>{a}</span>
            {/each}
          </div>
          <div class="ex"><code>{example(c)}</code></div>
          {#if fxRows}
            <dl>
              {#each fxRows.rows as r (r.label)}
                <dt>{r.label}</dt>
                <dd>{r.text}</dd>
              {/each}
              <dt>undo</dt>
              <dd>
                {fxRows.undo === "irreversible" ? "can't be taken back" : fxRows.undo === "local" ? `only ${thisDevice()} changes; nobody is told` : "another command puts it back"}
              </dd>
            </dl>
          {/if}
          <p class="term"><span class="muted">terminal</span> same command; <kbd>Ctrl-K</kbd> opens this list there too</p>
        {:else if cur?.target.kind === "buffer"}
          {@const v = app.view(cur.target.key)}
          <h2>{cur.label}</h2>
          <p class="what">{cur.hint}{cur.num ? ` · buffer ${cur.num}` : ""}</p>
          {#if v?.dto.topic}<p class="muted">{v.dto.topic}</p>{/if}
          {#if v}
            <p class="muted">
              {v.dto.for_you > 0 ? `${v.dto.for_you} for you · ` : ""}{v.dto.unread > 0 ? `${v.dto.unread} new` : "nothing new"}
            </p>
          {/if}
          {#if cur.num}<p class="term"><kbd>{cur.num <= 9 ? keys(`⌘${cur.num}`) : `${cur.num} ↩`}</kbd> jumps here · <code>/buffer {cur.num}</code></p>{/if}
        {:else if cur?.target.kind === "person"}
          <h2 style:color={nickColorVar(cur.label)}>{cur.label}</h2>
          <p class="what">Start a direct conversation on {cur.hint.replace(/^message · /, "")}. Only the two of you can read it.</p>
          <p class="term"><code>/query {cur.label}</code></p>
        {:else if cur?.target.kind === "join"}
          <h2>{cur.label}</h2>
          <p class="what">{cur.hint}</p>
          <p class="muted">Listed, so anyone on the network can join. You'll read from the moment you join, nothing earlier.</p>
          <p class="term"><code>/join {cur.label}</code></p>
        {:else if cur?.target.kind === "search"}
          <h2>Search {thisDevice()}</h2>
          <p class="what">Searches what {thisDevice()} has stored, every network. There is no server search: the server can't read your messages.</p>
        {:else if cur?.target.kind === "action"}
          <h2>{cur.label}</h2>
          <p class="what">{cur.hint}</p>
        {:else}
          <p class="muted tip">
            Every button in rainshadow is one of these commands, and every command works the same in the terminal app. <kbd>{keys("⌘/")}</kbd> lists the keys.
            Type a buffer's number (<kbd>8</kbd> <kbd>↩</kbd>) to jump straight to it.
          </p>
        {/if}
      </aside>
    </div>
    <div class="foot">
      <span><kbd>↑</kbd><kbd>↓</kbd> move</span>
      <span><kbd>↩</kbd> {cur?.target.kind === "command" && !cur.target.run ? "to composer" : "open"}</span>
      {#if cur?.target.kind === "command"}<span><kbd>⇥</kbd> and complete</span>{/if}
      <span class="grow"></span>
      <span><kbd>/</kbd> commands</span>
      <span><kbd>#</kbd> channels</span>
      <span><kbd>@</kbd> people</span>
      <span><kbd>0–9</kbd> buffer</span>
      <span><kbd>esc</kbd> close</span>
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
    padding-top: calc(var(--titlebar-h) + 64px);
    background: var(--scrim);
    animation: fade-in var(--dur-base) var(--ease-settle);
  }
  .box {
    width: 880px;
    max-width: calc(100vw - 32px);
    height: min(560px, 72vh);
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-xl);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--shadow);
    overflow: hidden;
    animation: rise-in var(--dur-calm) var(--ease-settle);
  }
  .qrow {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 16px;
    border-bottom: 1px solid var(--border);
  }
  .chip {
    flex: none;
    padding: 2px 8px;
    border-radius: var(--radius-sm);
    background: var(--accent-soft);
    color: var(--accent);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }
  .q {
    flex: 1;
    height: 52px;
    border: 0;
    background: transparent;
    font-size: var(--text-lg);
  }
  .q:focus-visible {
    box-shadow: none;
  }
  .panes {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(0, 1.35fr) minmax(0, 1fr);
  }
  ul {
    margin: 0;
    padding: 6px;
    list-style: none;
    overflow-y: auto;
    border-right: 1px solid var(--border);
  }
  .sec {
    padding: 8px 10px 3px;
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--fg-muted);
    letter-spacing: var(--tracking-label);
  }
  li button {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 30px;
    padding: 4px 8px;
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
  }
  li.sel button {
    background: var(--accent-soft);
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
  }
  .num {
    width: 16px;
    flex: none;
    text-align: right;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--fg-muted);
  }
  .ic {
    width: 16px;
    flex: none;
    display: inline-flex;
    justify-content: center;
    color: var(--fg-muted);
  }
  .ic .ty {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }
  .label {
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 60%;
  }
  .label.cmd {
    font-family: var(--font-mono);
    font-size: var(--text-md);
    font-weight: 500;
  }
  .hint {
    flex: 1;
    min-width: 0;
    color: var(--fg-muted);
    font-size: var(--text-sm);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--fg-dim);
  }
  .none {
    padding: 14px;
  }
  .detail {
    padding: 16px 18px;
    overflow-y: auto;
  }
  .detail h2 {
    margin: 0 0 4px;
    font-size: 16px;
    font-weight: 600;
    color: var(--fg-strong);
  }
  .detail h2.mono {
    font-family: var(--font-mono);
    font-size: 15px;
  }
  .what {
    margin: 0 0 10px;
    color: var(--fg-dim);
  }
  .pills {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 10px;
  }
  .pill {
    padding: 1px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--accent);
    color: var(--accent);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }
  .pill.opt {
    border-style: dashed;
    border-color: var(--border-strong);
    color: var(--fg-dim);
  }
  .ex {
    margin-bottom: 12px;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 6px 14px;
    margin: 0 0 12px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
    font-size: var(--text-sm);
  }
  dt {
    color: var(--fg-muted);
  }
  dd {
    margin: 0;
    color: var(--fg);
  }
  .term {
    font-size: var(--text-sm);
    color: var(--fg-dim);
  }
  .tip {
    padding: 12px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-lg);
    line-height: 1.8;
  }
  .foot {
    display: flex;
    gap: 14px;
    padding: 8px 14px;
    font-size: var(--text-sm);
    color: var(--fg-dim);
    border-top: 1px solid var(--border);
  }
  .foot kbd {
    margin-right: 3px;
  }
  .grow {
    flex: 1;
  }
  @container window (max-width: 760px) {
    .panes {
      grid-template-columns: minmax(0, 1fr);
    }
    .detail {
      display: none;
    }
  }
</style>
