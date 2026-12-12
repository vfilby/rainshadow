<!--
  Title bar (REDESIGN §2.2; nav P5, P6; trust P4; audit U3). Line one: `jpod / #general`
  (sans; the network dim; a secret channel's lock in place of `#`), the kind pill (`open · 5
  can read`, `secret · 4 can read`, `direct · blackberry`; click → Who can read), labelled tools
  (Find, Details, ⋯). Line two: the topic (click to change) and the roster in nick colours; a
  nick opens its card.
-->
<script lang="ts">
  import { keys } from "../lib/platform";
  import { tick } from "svelte";
  import { bufferKey, type MemberDto } from "../lib/api";
  import { nickColorVar } from "../lib/format";
  import { errText } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import { kindPill, rosterNames } from "../lib/state/shell";
  import Icon from "./Icon.svelte";
  import Sigil from "./Sigil.svelte";
  import Markdown from "./Markdown.svelte";

  const app = useApp();
  const shell = app.shell;
  const v = $derived(app.current);
  const id = $derived(v?.dto.id);
  const net = $derived(id && id.kind !== "status" ? app.net(id.network) : undefined);
  const members = $derived(id ? (app.members[bufferKey(id)] ?? null) : null);
  const titleParts = $derived.by(() => {
    const t = v?.dto.title ?? "";
    const m = /^(#.*?)(~[0-9a-z]+)?$/i.exec(t);
    return id?.kind === "channel" && m ? { name: m[1]!, tag: m[2] ?? null } : { name: t, tag: null };
  });
  const pill = $derived(
    id
      ? kindPill({
          kind: id.kind,
          closed: !!v?.dto.closed,
          inviteOnly: !!v?.dto.invite_only,
          members: members?.length ?? null,
          peer: v?.dto.title,
        })
      : null,
  );
  /** Everyone, ops first; how many fit is measured (`fit`), never clipped mid-name. */
  const everyone = $derived(id?.kind === "channel" && members ? rosterNames(members, Infinity).shown : null);
  const start = $derived(everyone ? (everyone.length <= 8 ? everyone.length : 2) : 0);
  let fit = $state(Infinity);
  const roster = $derived.by(() => {
    if (!everyone) return null;
    const n = Math.min(fit, start);
    return { shown: everyone.slice(0, n), more: everyone.length - n };
  });
  /** The roster's own grid cell (the room the topic leaves) and its content. */
  let rosterEl: HTMLElement | undefined = $state();
  let innerEl: HTMLElement | undefined = $state();
  /** Not even "N members" fits: show nothing rather than clip. */
  let rosterHidden = $state(false);
  let fitGen = 0;

  /** Drop names from the end until the content fits its cell. Later calls cancel earlier ones. */
  async function refit() {
    const gen = ++fitGen;
    fit = Infinity;
    rosterHidden = false;
    await tick();
    const room = () => rosterEl?.clientWidth ?? 0;
    const need = () => innerEl?.offsetWidth ?? 0;
    while (gen === fitGen && need() > room() + 0.5 && Math.min(fit, start) > 0) {
      fit = Math.min(fit, start) - 1;
      await tick();
    }
    if (gen === fitGen && need() > room() + 0.5) rosterHidden = true;
  }

  // Re-measure when the members or topic change, and whenever the cell resizes (a thread
  // opening, the window, the sidebar overlay).
  $effect(() => {
    void everyone;
    void v?.dto.topic;
    const el = rosterEl;
    if (!el) return;
    void refit();
    let w = el.clientWidth;
    const ro = new ResizeObserver(() => {
      if (el.clientWidth === w) return;
      w = el.clientWidth;
      void refit();
    });
    ro.observe(el);
    return () => ro.disconnect();
  });
  const notify = $derived(shell.notifyOf(v));
  const density = $derived(app.densityOf());
  const hasOverride = $derived(!!id && !!app.settings.density_overrides?.[bufferKey(id)]);

  let editing = $state(false);
  let draft = $state("");
  let topicError = $state<string | null>(null);
  let menuOpen = $state(false);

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
      shell.echo(`Topic of ${v?.dto.title} set`, `/topic ${draft.trim()}`);
    } catch (e) {
      topicError = errText(e);
    }
  }

  function focusOnMount(el: HTMLElement) {
    el.focus();
  }

  function openCard(e: MouseEvent, m: MemberDto) {
    if (!id || id.kind === "status") return;
    shell.nickCard = { network: id.network, member: m, anchor: e.currentTarget as HTMLElement };
  }

  function onWindowClick(e: MouseEvent) {
    if (menuOpen && !(e.target as HTMLElement).closest(".more-menu, .more-btn")) menuOpen = false;
  }

  function act(f: () => void) {
    menuOpen = false;
    f();
  }
</script>

<svelte:window onclick={onWindowClick} />

<header class="topbar" data-tauri-drag-region>
  <button class="icon-btn sb-toggle" aria-label="Show the sidebar" title="Sidebar" onclick={() => (shell.sidebarOverlay = !shell.sidebarOverlay)}>
    <Icon name="sidebar" />
  </button>
  <div class="ident" data-tauri-drag-region>
    <div class="l1" data-tauri-drag-region>
      {#if !id || id.kind === "status"}
        <h1 data-testid="buffer-title">status</h1>
      {:else}
        {#if net && id.kind !== "network"}
          <button class="crumb" style:--network-color={shell.netColor(net.id)} onclick={() => app.goTo({ kind: "network", network: net.id })} title="{net.name}: network notices and commands">{net.name}</button>
          <span class="slash" aria-hidden="true">/</span>
        {/if}
        <h1 data-testid="buffer-title">{#if v?.dto.closed && titleParts.tag}<Sigil secret label="secret channel" /><span class="sigil-gap" aria-hidden="true"></span>{titleParts.name.slice(1)}{:else}{titleParts.name}{/if}{#if titleParts.tag}<span class="tag">{titleParts.tag}</span>{/if}</h1>
        {#if pill}
          <button
            class="pill"
            class:closed={v?.dto.closed}
            onclick={() => shell.openWho("who")}
            title="Who can read {v?.dto.title}: members, files, settings ({keys('⌘⇧L')})"
            data-testid="kind-pill"
          >
            {#if id.kind === "channel" && v?.dto.invite_only}<span data-testid="title-invite-only">{pill.split(" · ")[0]}</span>{:else}<b>{pill.split(" · ")[0]}</b>{/if}
            {#if pill.includes(" · ")}<span class="pill-rest">&nbsp;·&nbsp;<span data-testid="member-count">{pill.split(" · ")[1]}</span></span>{/if}
          </button>
        {/if}
      {/if}
    </div>
    <div class="l2">
      {#if !id || id.kind === "status"}
        <span class="topic muted">global notices and errors</span>
      {:else if id.kind === "network"}
        {#if net}
          <span class="topic">
            you are <b>{net.my_nick}</b>{net.i_am_op ? " (op)" : ""} on {net.name}
            <span class="fp" title="your fingerprint in this network">{net.my_fingerprint}</span>
          </span>
        {/if}
      {:else if id.kind === "channel"}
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
          <button class="topic as-btn" title="Change the topic" onclick={startEdit} data-testid="topic">
            {#if v?.dto.topic}<Markdown text={v.dto.topic} inline />{:else}<span class="faint">set a topic…</span>{/if}
          </button>
        {/if}
      {:else}
        <span class="topic muted">only the two of you can read this</span>
      {/if}
      {#if roster}
        <span class="roster" class:hidden={rosterHidden} aria-label="Members" bind:this={rosterEl}>
          <span class="rinner" bind:this={innerEl}>{#each roster.shown as m, i (m.id)}{#if roster.more > 0 && i > 0}<span class="comma">,</span>{/if}<button
              class="rnick"
              style:color={nickColorVar(m.nick)}
              title="{m.nick}{m.op ? ' (op)' : ''}{m.is_me ? ' (you)' : ''}"
              onclick={(e) => openCard(e, m)}
              data-testid="roster-{m.nick}">{m.op ? "@" : ""}{m.nick}</button
            >{/each}{#if roster.more > 0}<button class="rmore" onclick={() => shell.openWho("members")} title="All members ({keys('⌘⇧L')})" data-testid="roster-more"
              >{roster.shown.length ? `+${roster.more}` : `${roster.more} members`}</button
            >{/if}</span>
        </span>
      {/if}
    </div>
  </div>

  {#if id && id.kind !== "status"}
    <div class="tools">
      <button class="tool" onclick={() => app.open({ kind: "search", scope: "buffer" })} title="Find in this buffer ({keys('⌘F')})" data-testid="open-search">
        <Icon name="search" size={14} /><span class="tl">Find</span>
      </button>
      {#if id.kind === "channel" || id.kind === "query"}
        {@const sid = id}
        <!-- Settings for this channel or conversation: the Details sheet (who can read, members,
             files, settings). Channels land on Settings, conversations on Who sees what. -->
        <button
          class="tool"
          onclick={() => app.open({ kind: "details", channel: sid, value: sid.kind === "channel" ? "settings" : "who" })}
          title={sid.kind === "channel" ? "Channel settings: who can read, members, files" : "Conversation settings: who can read, files"}
          aria-label={sid.kind === "channel" ? "Channel settings" : "Conversation settings"}
          data-testid="open-channel-settings"
        >
          <Icon name="tune" size={14} />
        </button>
      {/if}
      {#if app.settings.dev_mode}
        <button class="tool mono" title="Dev panel: IDs, epochs, mailboxes (/dev)" onclick={() => app.open({ kind: "dev", network: id.network })} data-testid="open-dev">dev</button>
      {/if}
      <span class="more-wrap">
        <button class="tool more-btn" aria-label="More" aria-haspopup="menu" aria-expanded={menuOpen} onclick={() => (menuOpen = !menuOpen)} data-testid="more-menu">
          <Icon name="more" size={14} />
        </button>
        {#if menuOpen}
          <div class="more-menu" role="menu">
            {#if id.kind === "channel"}
              {@const chan = id}
              <button role="menuitem" onclick={() => act(() => app.open({ kind: "invite_to_channel", channel: chan }))} data-testid="invite-to-channel">
                <Icon name="person-plus" size={14} />Add someone to {v?.dto.title}…
              </button>
            {/if}
            {#if net?.i_am_op}
              <button role="menuitem" onclick={() => act(() => app.open({ kind: "invite", network: net.id }))}>
                <Icon name="envelope" size={14} />Invite someone to {net.name}…<kbd>{keys("⌘I")}</kbd>
              </button>
            {/if}
            <button role="menuitem" onclick={() => act(() => app.open({ kind: "new_channel", network: id.network }))}>
              <Icon name="plus" size={14} />New channel…<kbd>{keys("⌘T")}</kbd>
            </button>
            {#if id.kind !== "network"}
              <hr />
              <div class="group" role="group" aria-label="Tell me about">
                <span class="label">tell me about</span>
                {#each [["all", "every line"], ["for_you", "only what's for me"], ["quiet", "nothing (quiet)"]] as [lvl, word] (lvl)}
                  <button
                    role="menuitemradio"
                    aria-checked={notify === lvl}
                    onclick={() => act(() => void shell.setNotify(id, lvl as "all" | "for_you" | "quiet"))}
                    data-testid="notify-{lvl}"
                  >
                    <span class="check">{#if notify === lvl}<Icon name="check" size={13} />{/if}</span>{word}
                  </button>
                {/each}
              </div>
              <hr />
              <div class="group" role="group" aria-label="Layout here">
                <span class="label">layout here</span>
                {#each [["letter", "Letter: runs under one name"], ["log", "Log: one line per message"]] as [d, word] (d)}
                  <button role="menuitemradio" aria-checked={density === d} onclick={() => act(() => app.setDensity(d as "letter" | "log", bufferKey(id)))} data-testid="density-{d}">
                    <span class="check">{#if density === d}<Icon name="check" size={13} />{/if}</span>{word}
                  </button>
                {/each}
                {#if hasOverride}
                  <button role="menuitem" onclick={() => act(() => app.setDensity(null, bufferKey(id)))}><span class="check"></span>Use the default ({keys("⌘⇧D")})</button>
                {/if}
              </div>
            {/if}
            {#if net}
              <hr />
              <button role="menuitem" onclick={() => act(() => app.open({ kind: "privacy", network: net.id }))}>
                <Icon name="eye" size={14} />What the server sees
              </button>
            {/if}
          </div>
        {/if}
      </span>
    </div>
  {/if}
</header>

<style>
  .topbar {
    container: topbar / inline-size;
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 56px;
    padding: var(--titlebar-h) 12px 0 18px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-chat);
  }
  .sb-toggle {
    display: none;
  }
  @container window (max-width: 699px) {
    .sb-toggle {
      display: inline-flex;
    }
    .topbar {
      padding-left: 8px;
    }
  }
  .ident {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 8px 0;
  }
  .l1 {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }
  /* Topic and roster are separate cells: the topic takes what it needs first, the roster
     gets the rest and drops whole names to fit it (never overlapping, never clipped). */
  .l2 {
    display: grid;
    grid-template-columns: minmax(0, max-content) minmax(0, 1fr);
    align-items: baseline;
    column-gap: 12px;
    min-width: 0;
  }
  .l2 > :first-child {
    grid-column: 1;
  }
  .crumb {
    flex: none;
    border: 0;
    background: none;
    padding: 0;
    font-size: 15px;
    font-weight: 500;
    color: var(--fg-muted);
  }
  .crumb:hover {
    color: var(--network-color);
  }
  .slash {
    color: var(--fg-faint);
    margin: 0 -2px;
  }
  h1 {
    margin: 0;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    font-size: 15px;
    font-weight: 600;
    color: var(--fg-strong);
    white-space: nowrap;
  }
  .tag {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    font-weight: 400;
    color: var(--fg-muted);
  }
  .pill {
    flex: none;
    align-self: center;
    display: inline-flex;
    align-items: baseline;
    height: 22px;
    padding: 2px 9px;
    border-radius: 11px;
    border: 1px solid var(--border-strong);
    background: transparent;
    font-size: var(--text-sm);
    color: var(--fg-dim);
  }
  .pill b {
    font-weight: 600;
    color: var(--fg);
  }
  .pill:hover {
    background: var(--bg-hover);
  }
  .pill-rest {
    white-space: pre;
  }
  /* the lock stands where # would, but # touches the name; give the lock a hair of air */
  .sigil-gap {
    display: inline-block;
    width: 0.18em;
  }
  .topic {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--fg-muted);
    font-size: var(--text-md);
  }
  .topic b {
    color: var(--fg-dim);
  }
  .as-btn {
    border: 0;
    background: transparent;
    padding: 0 6px;
    margin-left: -6px;
    border-radius: var(--radius-sm);
    text-align: left;
  }
  .as-btn:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .faint {
    font-style: italic;
  }
  .fp {
    margin-left: 8px;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--fg-muted);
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
  /* The topic has priority: the roster takes what's left and drops names to fit it. */
  .roster {
    grid-column: 2;
    min-width: 0;
    overflow: hidden;
    text-align: right;
    white-space: nowrap;
  }
  .roster.hidden {
    visibility: hidden;
  }
  .rinner {
    display: inline-flex;
    align-items: baseline;
    gap: 2px;
  }
  .rnick,
  .rmore {
    border: 0;
    background: none;
    padding: 1px 3px;
    border-radius: var(--radius-xs);
    font-size: var(--text-sm);
    white-space: nowrap;
  }
  .rnick:hover,
  .rmore:hover {
    background: var(--bg-hover);
  }
  .rmore {
    color: var(--fg-muted);
  }
  .comma {
    color: var(--fg-muted);
    margin-left: -3px;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 4px;
    align-self: flex-start;
    margin-top: 12px;
  }
  .tool {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 8px;
    border-radius: var(--radius);
    border: 1px solid transparent;
    background: transparent;
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
  .tool:hover,
  .tool[aria-expanded="true"] {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .tool.mono {
    font-family: var(--font-mono);
    border-color: var(--border-strong);
  }
  /* The title bar's own width (a thread may hold the right column): labels go first, then
     the roster, then the breadcrumb; the title and topic stay. */
  @container topbar (max-width: 760px) {
    .tl {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip: rect(0, 0, 0, 0);
    }
  }
  @container topbar (max-width: 440px) {
    .roster {
      display: none;
    }
  }
  @container topbar (max-width: 460px) {
    .crumb,
    .slash,
    .pill-rest {
      display: none;
    }
  }
  .more-wrap {
    position: relative;
  }
  .more-menu {
    position: absolute;
    z-index: 30;
    top: 30px;
    right: 0;
    min-width: 260px;
    padding: 5px;
    display: flex;
    flex-direction: column;
    background: var(--bg-raised);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    box-shadow: var(--elev-2);
    animation: fade-in var(--dur-quick) var(--ease-settle);
  }
  .more-menu button {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 26px;
    padding: 4px 10px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    text-align: left;
    white-space: nowrap;
  }
  .more-menu button :global(.icon) {
    color: var(--fg-muted);
  }
  .more-menu button:hover,
  .more-menu button:focus-visible {
    background: var(--accent-soft);
    color: var(--fg-strong);
  }
  .more-menu kbd {
    margin-left: auto;
  }
  .more-menu hr {
    width: 100%;
    border: 0;
    border-top: 1px solid var(--border);
    margin: 4px 0;
  }
  .group {
    display: flex;
    flex-direction: column;
  }
  .group .label {
    padding: 2px 10px;
  }
  .check {
    display: inline-flex;
    width: 14px;
    color: var(--accent);
  }
</style>
