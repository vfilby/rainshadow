<!--
  Sidebar (REDESIGN §2.1; nav P2, P3; keys P1; trust P10). Top to bottom: Jump (⌘K), Catch-up
  (⌘0, the GUI's buffer 0), For you (what needs me, with why), then one band per network ("as
  tahlequah @", local colour, rain when its server is out of reach) over a flat numbered list:
  channels (secret ones with a lock in place of `#`, and their faint tag), sections as a faint
  inline divider, then DMs in nick colour. Counts only for what's for you; ordinary unread is
  bold + a dot; quiet is dim. The horizon at the foot is the connection indicator.
  Arranging (SPEC §8.10, private to me, on all my devices): drag channels, section dividers
  and network bands; right-click a channel or a divider for the same moves from a menu.
-->
<script lang="ts">
  import { here, keys } from "../lib/platform";
  import { bufferKey, type BufferRef } from "../lib/api";
  import { nickColorVar } from "../lib/format";
  import { errText, type BufView } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import { forYouRows, NETWORK_PALETTE, reasonText, sidebarMark, whenText, type ForYouItem } from "../lib/state/shell";
  import Horizon from "./Horizon.svelte";
  import Icon from "./Icon.svelte";
  import ChanTitle from "./ChanTitle.svelte";
  import Sigil from "./Sigil.svelte";

  const app = useApp();
  const shell = app.shell;
  let menuFor = $state<string | null>(null);

  const numbers = $derived(new Map(shell.numbered.map((b, i) => [bufferKey(b.dto.id), i + 1])));
  const fy = $derived(forYouRows(shell.forYou));
  const forYouTotal = $derived(shell.forYou.reduce((n, i) => n + i.count, 0));

  function select(b: BufView) {
    shell.sidebarOverlay = false;
    void shell.go(bufferKey(b.dto.id));
  }

  function onWindowClick(e: MouseEvent) {
    if (menuFor && !(e.target as HTMLElement).closest(".net-menu, .net-more")) menuFor = null;
    if (chanMenu && !(e.target as HTMLElement).closest(".chan-menu")) chanMenu = null;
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

  /** `#offshore~n7edv4` → name `offshore`, tag `~n7edv4`. */
  function split(title: string): { name: string; tag: string | null } {
    const m = /^#?(.*?)(~[0-9a-z]+)?$/i.exec(title);
    return { name: m?.[1] ?? title, tag: m?.[2] ?? null };
  }

  function openForYou(it: ForYouItem) {
    shell.sidebarOverlay = false;
    void shell.open(it);
  }

  function menuAct(f: () => void) {
    menuFor = null;
    chanMenu = null;
    f();
  }

  // ----- arranging my sidebar (SPEC §8.10) -----

  type Drag =
    | { kind: "channel"; id: BufferRef & { kind: "channel" } }
    | { kind: "section"; network: string; name: string }
    | { kind: "network"; id: string };
  let drag = $state<Drag | null>(null);
  /** Where a drop would land: a target key and which side of it. */
  let dropAt = $state<{ key: string; after: boolean } | null>(null);
  /** Right-click menu: a channel row (`key`) or a section divider (`network/name`). */
  let chanMenu = $state<{ kind: "channel"; key: string } | { kind: "section"; key: string } | null>(null);

  function after(e: DragEvent): boolean {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return e.clientY > r.top + r.height / 2;
  }

  function startDrag(e: DragEvent, d: Drag) {
    drag = d;
    if (e.dataTransfer) {
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData("text/plain", "");
    }
  }

  function endDrag() {
    drag = null;
    dropAt = null;
  }

  function over(e: DragEvent, key: string, ok: boolean, side = true) {
    if (!ok) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    dropAt = { key, after: side && after(e) };
  }

  /** The channel after `b` in its section (null: it's the last). */
  function nextInSection(s: (typeof app.sidebar)[number], b: BufView): BufferRef | null {
    const g = s.groups.find((x) => x.channels.includes(b));
    const i = g ? g.channels.indexOf(b) : -1;
    return g?.channels[i + 1]?.dto.id ?? null;
  }

  function dropOnRow(e: DragEvent, s: (typeof app.sidebar)[number], b: BufView) {
    const d = drag;
    const side = after(e);
    endDrag();
    if (d?.kind !== "channel" || bufferKey(d.id) === bufferKey(b.dto.id)) return;
    e.preventDefault();
    const before = side ? nextInSection(s, b) : b.dto.id;
    void app.arrange((be) => be.moveChannel(d.id, b.dto.section ?? "", before));
  }

  function dropOnSection(e: DragEvent, s: (typeof app.sidebar)[number], g: (typeof s.groups)[number]) {
    const d = drag;
    const side = after(e);
    endDrag();
    e.preventDefault();
    if (d?.kind === "channel") {
      // Onto a divider: first in that section.
      void app.arrange((be) => be.moveChannel(d.id, g.name ?? "", g.channels[0]?.dto.id ?? null));
    } else if (d?.kind === "section" && g.name !== null && d.name !== g.name) {
      const named = s.groups.filter((x) => x.name !== null);
      const before = side ? (named[named.indexOf(g) + 1]?.name ?? null) : g.name;
      void app.arrange((be) => be.moveSection(s.net.id, d.name, before));
    }
  }

  function dropOnNetwork(e: DragEvent, i: number) {
    const d = drag;
    const side = after(e);
    endDrag();
    if (d?.kind !== "network") return;
    e.preventDefault();
    const nets = app.sidebar.map((x) => x.net.id);
    const before = side ? (nets[i + 1] ?? null) : nets[i]!;
    if (before === d.id) return;
    void app.arrange((be) => be.moveNetwork(d.id, before));
  }

  function sameNet(id: string): boolean {
    return (drag?.kind === "channel" && drag.id.network === id) || (drag?.kind === "section" && drag.network === id);
  }

  /** "New section…" / "Rename section…": the composer takes it from here, like Change nick…. */
  function sectionCommand(b: BufView, text: string) {
    select(b);
    app.requestComposer({ text });
  }
</script>

<svelte:window onclick={onWindowClick} />

{#snippet row(b: BufView, s?: (typeof app.sidebar)[number])}
  {@const k = bufferKey(b.dto.id)}
  {@const notify = shell.notifyOf(b)}
  {@const mark = sidebarMark(b.dto, notify)}
  {@const isChan = b.dto.id.kind === "channel"}
  {@const t = isChan ? split(b.dto.title) : { name: b.dto.title, tag: null }}
  {@const id = b.dto.id}
  <button
    class="row"
    class:drop-before={dropAt?.key === k && !dropAt.after}
    class:drop-after={dropAt?.key === k && dropAt.after}
    draggable={isChan}
    ondragstart={(e) => id.kind === "channel" && startDrag(e, { kind: "channel", id })}
    ondragend={endDrag}
    ondragover={(e) => s && over(e, k, drag?.kind === "channel" && sameNet(s.net.id))}
    ondragleave={() => dropAt?.key === k && (dropAt = null)}
    ondrop={(e) => s && dropOnRow(e, s, b)}
    oncontextmenu={(e) => {
      if (!isChan) return;
      e.preventDefault();
      menuFor = null;
      chanMenu = { kind: "channel", key: k };
    }}
    class:active={k === app.currentKey}
    class:unread={b.dto.unread > 0 && notify !== "quiet"}
    class:quiet={notify === "quiet"}
    aria-current={k === app.currentKey ? "page" : undefined}
    data-testid="buf-{b.dto.title}"
    onclick={() => select(b)}
  >
    <span class="num" aria-hidden="true">{numbers.get(k) ?? ""}</span>
    {#if isChan}<span class="hash" aria-hidden="true"><Sigil secret={b.dto.closed} /></span>{/if}
    <span class="title">
      {#if b.dto.id.kind === "query"}
        <span class="nick" style:color={nickColorVar(b.dto.title)}>{t.name}</span>
      {:else}
        <span class="name">{t.name}</span>{#if t.tag}<span class="tag">{t.tag}</span>{/if}
      {/if}
    </span>
    {#if b.dto.closed}<span class="sr-only">, secret channel</span>{/if}
    {#if mark.kind === "count"}
      <span class="count" aria-label="{mark.n} for you">{mark.n}</span>
    {:else if mark.kind === "dot"}
      <span class="dot" aria-hidden="true"></span><span class="sr-only">, unread</span>
    {:else if notify === "quiet"}
      <span class="word">quiet</span>
    {:else if b.dto.invite_only}
      <span class="word" title="invite-only: listed, but only members can add people" data-testid="invite-only-{b.dto.title}">invite</span>
    {/if}
  </button>
  {#if s && id.kind === "channel" && chanMenu?.kind === "channel" && chanMenu.key === k}
    {@const sections = s.groups.map((g) => g.name).filter((n): n is string => n !== null && n !== b.dto.section)}
    <div class="net-menu chan-menu" role="menu" aria-label="Arrange {b.dto.title}" data-testid="chan-menu-{b.dto.title}">
      <button role="menuitem" onclick={() => menuAct(() => void app.arrange((be) => be.stepChannel(id, true)))}>Move up</button>
      <button role="menuitem" onclick={() => menuAct(() => void app.arrange((be) => be.stepChannel(id, false)))}>Move down</button>
      <hr />
      <span class="menu-label">move to a section, yours only</span>
      {#each sections as name (name)}
        <button role="menuitem" onclick={() => menuAct(() => void app.arrange((be) => be.moveChannel(id, name, null)))}>{name}</button>
      {/each}
      {#if b.dto.section}
        <button role="menuitem" onclick={() => menuAct(() => void app.arrange((be) => be.moveChannel(id, "", null)))}>No section</button>
      {/if}
      <button role="menuitem" onclick={() => menuAct(() => sectionCommand(b, "/section "))}>New section…</button>
    </div>
  {/if}
{/snippet}

<nav class="sidebar" data-region="sidebar" aria-label="Networks and buffers">
  <div class="top" data-tauri-drag-region>
    <button class="switcher" onclick={() => app.open({ kind: "switcher" })} aria-label="Jump to or run ({keys('⌘K')})" data-testid="open-switcher">
      <Icon name="search" size={14} />
      <span class="grow">Jump to or run…</span><kbd>{keys("⌘K")}</kbd>
    </button>
  </div>

  <div class="list scroll">
    <button
      class="catchup"
      class:active={shell.inCatchUp}
      aria-current={shell.inCatchUp ? "page" : undefined}
      onclick={() => {
        shell.sidebarOverlay = false;
        void shell.showCatchUp();
      }}
      data-testid="catchup-row"
    >
      <Icon name="dawn" size={15} />
      <span class="grow">Catch-up</span>
      {#if forYouTotal > 0}<span class="count" aria-label="{forYouTotal} for you">{forYouTotal}</span>{/if}
      <kbd>{keys("⌘0")}</kbd>
    </button>

    {#if fy.rows.length > 0}
      <section class="foryou" aria-label="For you" data-testid="for-you">
        <h2 class="label head"><span>for you</span><span class="hint"><kbd>{keys("⌥A")}</kbd> next</span></h2>
        {#each fy.rows as it (it.key)}
          <button class="fy" style:--network-color={shell.netColor(it.network)} onclick={() => openForYou(it)} data-testid="for-you-row">
            <span class="fy-top">
              <span class="fy-title" style:color={it.reason === "direct" ? nickColorVar(it.title) : undefined}>
                {#if it.root}<Icon name="thread" size={12} />{it.title}{:else}<ChanTitle buffer={it.buffer} title={it.title} />{/if}
              </span>
              <span class="fy-where">· {it.where}</span>
              <span class="fy-time">{whenText(it.ts_ms)}</span>
            </span>
            <span class="fy-why">
              {#if it.reason === "followed"}
                <b>{it.count} new {it.count === 1 ? "reply" : "replies"}</b> in a thread you follow
              {:else if it.line && it.reason === "direct"}
                {it.line.text}
              {:else if it.line}
                <span style:color={nickColorVar(it.line.nick)}>{it.line.nick}</span>: {it.line.text}
              {:else}
                {reasonText(it)}
              {/if}
            </span>
          </button>
        {/each}
        {#if fy.more > 0}
          <button class="more" onclick={() => void shell.showCatchUp()}>+{fy.more} more in Catch-up</button>
        {/if}
      </section>
    {/if}

    {#each app.sidebar as s, si (s.net.id)}
      {@const status = app.serverStatus[s.net.server_url]}
      {@const serverVersion = app.serverVersion(s.net.server_url)}
      {@const serverUpdate = app.serverUpdate(s.net.server_url)}
      {@const serverHost = s.net.server_url.replace(/^https?:\/\//, "")}
      {@const netActive = !!s.netBuf && bufferKey(s.netBuf.dto.id) === app.currentKey}
      <section class="net" aria-label="Network {s.net.name}" style:--network-color={shell.netColor(s.net.id)}>
        <div
          class="band"
          class:active={netActive}
          class:drop-before={dropAt?.key === s.net.id && !dropAt.after}
          class:drop-after={dropAt?.key === s.net.id && dropAt.after}
          draggable="true"
          role="group"
          ondragstart={(e) => startDrag(e, { kind: "network", id: s.net.id })}
          ondragend={endDrag}
          ondragover={(e) => over(e, s.net.id, drag?.kind === "network")}
          ondragleave={() => dropAt?.key === s.net.id && (dropAt = null)}
          ondrop={(e) => dropOnNetwork(e, si)}
        >
          <button
            class="band-name"
            data-testid="net-{s.net.name}"
            onclick={() => s.netBuf && select(s.netBuf)}
            aria-current={netActive ? "page" : undefined}
            title="{s.net.name}: network notices and commands"
          >
            <span class="ridge"><Icon name="ridge" size={16} /></span>
            <span class="nname">{s.net.name}</span>
            {#if status && !status.reachable}
              <span class="rain" title="{s.net.name}'s server is out of reach; messages wait on {here()}"><Icon name="rain" size={14} label="out of reach" /></span>
            {/if}
            <span class="as">as <b>{s.net.my_nick}</b>{#if s.net.i_am_op}<span class="op" title="you are an op here">&nbsp;@</span>{/if}</span>
          </button>
          {#if serverUpdate}
            <button
              class="icon-btn server-update"
              data-testid="server-update-{s.net.name}"
              aria-label="{serverHost} runs rainshadow {serverVersion}; {serverUpdate} is out"
              title="{serverHost} runs rainshadow {serverVersion} · {serverUpdate} is out. Whoever runs it can update it."
              onclick={() => app.open({ kind: "privacy", network: s.net.id })}
            >
              <Icon name="info" size={14} />
            </button>
          {/if}
          <span class="band-actions">
            <button class="icon-btn" aria-label="New channel in {s.net.name}" title="New channel" onclick={() => app.open({ kind: "new_channel", network: s.net.id })}>
              <Icon name="plus" size={14} />
            </button>
            <button
              class="icon-btn net-more"
              aria-label="More for {s.net.name}"
              aria-haspopup="menu"
              aria-expanded={menuFor === s.net.id}
              onclick={() => (menuFor = menuFor === s.net.id ? null : s.net.id)}
            >
              <Icon name="more" size={14} />
            </button>
          </span>
          {#if menuFor === s.net.id}
            <div class="net-menu" role="menu">
              <div class="server-line" data-testid="server-line-{s.net.name}">
                <span class="label">server</span>
                <span class="host">{serverHost}</span>
                <span class="ver">
                  {#if serverVersion}rainshadow {serverVersion}{:else}version not known yet{/if}
                  {#if serverUpdate}<span class="behind" title="Whoever runs the server can update it.">· {serverUpdate} is out</span>{/if}
                </span>
              </div>
              <hr />
              {#if s.net.i_am_op}
                <button role="menuitem" onclick={() => menuAct(() => app.open({ kind: "invite", network: s.net.id }))}>Invite someone to {s.net.name}…</button>
              {/if}
              <button role="menuitem" onclick={() => menuAct(() => app.open({ kind: "new_channel", network: s.net.id }))}>New channel…</button>
              <button role="menuitem" onclick={() => menuAct(() => app.open({ kind: "directory", network: s.net.id }))}>Browse channels…</button>
              <button
                role="menuitem"
                onclick={() =>
                  menuAct(() => {
                    if (s.netBuf) select(s.netBuf);
                    app.requestComposer({ text: "/nick " });
                  })}>Change nick…</button
              >
              <button role="menuitem" onclick={() => menuAct(() => app.open({ kind: "privacy", network: s.net.id }))}>What the server sees</button>
              <hr />
              <span class="menu-label">your sidebar, on all your devices</span>
              <button role="menuitem" disabled={si === 0} onclick={() => menuAct(() => void app.arrange((be) => be.stepNetwork(s.net.id, true)))}>Move {s.net.name} up</button>
              <button role="menuitem" disabled={si === app.sidebar.length - 1} onclick={() => menuAct(() => void app.arrange((be) => be.stepNetwork(s.net.id, false)))}>Move {s.net.name} down</button>
              <button
                role="menuitem"
                onclick={() =>
                  menuAct(() =>
                    void app.arrange(async (be) => {
                      await be.resetLayout(s.net.id);
                      app.toast(`${s.net.name}: back to the shared groups, on all your devices`);
                    }),
                  )}>Reset my sections</button
              >
              <div class="swatches" role="group" aria-label="Colour for {s.net.name} ({here()} only)">
                <span class="label">colour, {here()} only</span>
                <span class="sw-row">
                  {#each NETWORK_PALETTE as c (c.slot)}
                    <button
                      class="sw"
                      class:on={shell.netSlot(s.net.id) === c.slot}
                      style:--sw="var(--nick-{c.slot})"
                      aria-label={c.name}
                      aria-pressed={shell.netSlot(s.net.id) === c.slot}
                      title={c.name}
                      onclick={() => shell.setNetColor(s.net.id, c.slot)}
                    ></button>
                  {/each}
                </span>
              </div>
              <hr />
              <button role="menuitem" class="danger" onclick={() => menuAct(() => app.open({ kind: "leave_network", network: s.net.id }))}>Leave network…</button>
            </div>
          {/if}
        </div>

        <h3
          class="label sub"
          class:drop-after={dropAt?.key === `${s.net.id}/` && drag?.kind === "channel"}
          data-testid="sub-channels-{s.net.name}"
          ondragover={(e) => over(e, `${s.net.id}/`, drag?.kind === "channel" && sameNet(s.net.id), false)}
          ondragleave={() => dropAt?.key === `${s.net.id}/` && (dropAt = null)}
          ondrop={(e) => {
            const d = drag;
            endDrag();
            const first = s.groups[0]?.name === null ? (s.groups[0].channels[0]?.dto.id ?? null) : null;
            if (d?.kind === "channel") void app.arrange((be) => be.moveChannel(d.id, "", first));
          }}
        >
          <span>channels</span>
          <button class="sub-add" aria-label="New channel in {s.net.name}" title="New channel" onclick={() => app.open({ kind: "new_channel", network: s.net.id })}><Icon name="plus" size={11} /></button>
        </h3>
        {#each s.groups as g (g.key ?? "")}
          {@const foldable = g.key !== null && g.channels.length > 5}
          {@const folded = foldable && app.groupCollapsed(g.key)}
          {#if g.key !== null && g.name !== null}
            {@const key = g.key}
            {@const name = g.name}
            {@const named = s.groups.filter((x) => x.name !== null)}
            <div
              class="section-head"
              class:drop-before={dropAt?.key === key && !dropAt.after}
              class:drop-after={dropAt?.key === key && dropAt.after}
              draggable="true"
              role="group"
              ondragstart={(e) => startDrag(e, { kind: "section", network: s.net.id, name })}
              ondragend={endDrag}
              ondragover={(e) => over(e, key, sameNet(s.net.id), drag?.kind === "section")}
              ondragleave={() => dropAt?.key === key && (dropAt = null)}
              ondrop={(e) => dropOnSection(e, s, g)}
              oncontextmenu={(e) => {
                e.preventDefault();
                menuFor = null;
                chanMenu = { kind: "section", key };
              }}
            >
              {#if foldable}
                <button class="divider" aria-expanded={!folded} data-testid="group-{s.net.name}-{g.name}" onclick={() => app.toggleGroup(key)}>
                  <span class="caret" class:folded><Icon name="chevron" size={11} /></span><span>{g.name}</span><span class="line"></span>
                </button>
              {:else}
                <div class="divider" data-testid="group-{s.net.name}-{g.name}"><span>{g.name}</span><span class="line"></span></div>
              {/if}
              {#if chanMenu?.kind === "section" && chanMenu.key === key}
                {@const first = g.channels[0]!}
                <div class="net-menu chan-menu" role="menu" aria-label="Arrange section {name}" data-testid="section-menu-{s.net.name}-{name}">
                  <span class="menu-label">your section, on all your devices</span>
                  <button role="menuitem" disabled={named[0] === g} onclick={() => menuAct(() => void app.arrange((be) => be.stepSection(s.net.id, name, true)))}>Move section up</button>
                  <button role="menuitem" disabled={named.at(-1) === g} onclick={() => menuAct(() => void app.arrange((be) => be.stepSection(s.net.id, name, false)))}>Move section down</button>
                  <button role="menuitem" onclick={() => menuAct(() => sectionCommand(first, "/section rename "))}>Rename section…</button>
                </div>
              {/if}
            </div>
          {/if}
          {#each g.channels as b (bufferKey(b.dto.id))}
            <!-- a folded section still shows the channel you're in -->
            {#if !folded || bufferKey(b.dto.id) === app.currentKey}
              <div class="row-wrap">{@render row(b, s)}</div>
            {/if}
          {/each}
        {/each}
        <h3 class="label sub" data-testid="sub-direct-{s.net.name}">
          <span>direct messages</span>
          <button class="sub-add" aria-label="Message someone on {s.net.name}" title="Message someone" onclick={() => app.open({ kind: "switcher", value: "@" })}><Icon name="plus" size={11} /></button>
        </h3>
        {#each s.queries as b (bufferKey(b.dto.id))}
          {@render row(b)}
        {/each}
        {#if s.queries.length === 0}
          <button class="row someone" onclick={() => app.open({ kind: "switcher", value: "@" })} data-testid="sub-dms-{s.net.name}">
            <span class="num"></span><Icon name="plus" size={12} /><span class="title">message someone…</span>
          </button>
        {/if}
      </section>
    {/each}

    {#if app.pending.length > 0}
      <section class="pending" aria-label="Joins waiting for an inviter">
        <h2 class="label">waiting to be let in</h2>
        {#each app.pending as p (p.id)}
          <div class="pj" data-testid="pending-join">
            <div class="pj-main">
              <Icon name="cloud" size={14} />
              <span><b>{p.nick}</b> on <span class="mono">{p.server_url.replace(/^https?:\/\//, "")}</span></span>
            </div>
            <div class="pj-fp mono" title="inviter's fingerprint">{p.inviter_fingerprint}</div>
            {#if p.link_code}
              <div class="pj-code" data-testid="pending-join-code">
                Type <b class="mono">{p.link_code.slice(0, 3)} {p.link_code.slice(3)}</b> on your other device
              </div>
            {/if}
            <div class="pj-foot">
              <span class="muted">asked {age(p.since_ms)}{age(p.since_ms) === "just now" ? "" : " ago"}</span>
              <button class="link" onclick={() => cancelJoin(p.id)}>Cancel</button>
            </div>
          </div>
        {/each}
      </section>
    {/if}
  </div>

  <Horizon />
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
    container: sidebar / size;
  }
  .top {
    padding: calc(var(--titlebar-h) + 10px) 10px 6px;
  }
  .switcher {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 6px 0 10px;
    border-radius: var(--radius);
    border: 1px solid var(--border);
    background: var(--bg-sunk);
    color: var(--fg-muted);
    text-align: left;
  }
  .switcher:hover {
    border-color: var(--border-strong);
    color: var(--fg-dim);
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .list {
    flex: 1;
    min-height: 0;
    padding: 2px 8px 12px;
  }

  /* ---- Catch-up ---- */
  .catchup {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 9px;
    height: 32px;
    margin-top: 2px;
    padding: 0 8px 0 9px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--fg);
    font-weight: 600;
    text-align: left;
  }
  .catchup :global(.icon) {
    color: var(--fg-muted);
  }
  .catchup:hover {
    background: var(--bg-hover);
  }
  .catchup.active {
    background: var(--bg-active);
    color: var(--fg-strong);
  }

  /* ---- For you ---- */
  .foryou {
    margin-top: 10px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin: 0 0 4px;
    padding: 0 8px;
  }
  .hint {
    font-weight: 400;
    color: var(--fg-muted);
  }
  .hint kbd {
    padding: 0 3px;
  }
  .fy {
    position: relative;
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 5px 8px 6px 11px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
    color: var(--fg);
  }
  .fy::before {
    content: "";
    position: absolute;
    left: 2px;
    top: 6px;
    bottom: 6px;
    width: 3px;
    border-radius: 2px;
    background: var(--network-color);
  }
  .fy:hover {
    background: var(--bg-hover);
  }
  .fy-top {
    display: flex;
    align-items: baseline;
    gap: 4px;
    min-width: 0;
  }
  .fy-title {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-weight: 650;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
    flex: 0 1 auto;
  }
  .fy-title :global(.icon) {
    color: var(--fg-muted);
  }
  .fy-where {
    flex: 0 100 auto;
    min-width: 0;
    color: var(--fg-muted);
    font-size: var(--text-sm);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .fy-time {
    margin-left: auto;
    flex: none;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--fg-muted);
  }
  .fy-why {
    font-size: var(--text-sm);
    color: var(--fg-dim);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .fy-why b {
    color: var(--accent);
    font-weight: 600;
  }
  .more {
    border: 0;
    background: none;
    padding: 2px 11px;
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .more:hover {
    color: var(--fg);
  }

  /* ---- network bands ---- */
  .net {
    margin-top: 14px;
  }
  .band {
    position: relative;
    display: flex;
    align-items: center;
    border-radius: var(--radius);
  }
  .band.active {
    background: var(--bg-active);
  }
  .band-name {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 7px;
    height: 30px;
    padding: 0 6px 0 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
    color: var(--fg-strong);
  }
  .band-name:hover {
    background: var(--bg-hover);
  }
  .ridge {
    display: inline-flex;
    color: var(--network-color);
  }
  .ridge :global(.icon) {
    stroke-width: 1.75;
  }
  .nname {
    font-size: 14px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .rain {
    display: inline-flex;
    color: var(--rain);
  }
  /* Beside the name, always (not only on hover): it says the server is behind. */
  .band .server-update {
    flex: none;
    color: var(--accent);
  }
  .as {
    margin-left: auto;
    flex: none;
    font-size: var(--text-sm);
    color: var(--fg-muted);
    white-space: nowrap;
  }
  .as b {
    font-weight: 600;
    color: var(--fg-dim);
  }
  .op {
    color: var(--accent);
    font-family: var(--font-mono);
  }
  .band-actions {
    display: none;
    flex: none;
  }
  .band:hover .band-actions,
  .band:focus-within .band-actions {
    display: flex;
  }
  .band:hover .as,
  .band:focus-within .as {
    display: none;
  }
  .net-menu {
    position: absolute;
    z-index: 20;
    top: 32px;
    right: 0;
    min-width: 220px;
    padding: 5px;
    display: flex;
    flex-direction: column;
    background: var(--bg-raised);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    box-shadow: var(--elev-2);
    animation: fade-in var(--dur-quick) var(--ease-settle);
  }
  .net-menu > button {
    text-align: left;
    min-height: 26px;
    padding: 4px 10px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
  }
  .net-menu > button:hover,
  .net-menu > button:focus-visible {
    background: var(--accent-soft);
    color: var(--fg-strong);
  }
  .net-menu .danger {
    color: var(--danger);
  }
  .net-menu > button:disabled {
    color: var(--fg-faint);
    background: transparent;
  }
  .menu-label {
    padding: 4px 10px 2px;
    font-size: var(--text-sm);
    color: var(--fg-dim);
  }
  .row-wrap,
  .section-head {
    position: relative;
  }
  .chan-menu {
    top: 26px;
    left: 22px;
    right: auto;
  }
  /* Where a dragged channel, section or network would land. */
  .drop-before {
    box-shadow: inset 0 2px 0 var(--accent);
  }
  .drop-after {
    box-shadow: inset 0 -2px 0 var(--accent);
  }
  .net-menu hr {
    width: 100%;
    border: 0;
    border-top: 1px solid var(--border);
    margin: 4px 0;
  }
  .server-line {
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 4px 10px 2px;
    font-size: var(--text-sm);
    color: var(--fg-dim);
  }
  .server-line .host {
    color: var(--fg-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .server-line .behind {
    color: var(--accent);
  }
  .swatches {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 6px 10px 4px;
  }
  .sw-row {
    display: flex;
    gap: 6px;
  }
  .sw {
    width: 18px;
    height: 18px;
    padding: 0;
    border-radius: 50%;
    border: 2px solid transparent;
    background: var(--sw);
  }
  .sw.on {
    border-color: var(--fg-strong);
  }

  /* ---- buffers ---- */
  .row {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 4px;
    height: var(--row-h);
    padding: 0 8px 0 2px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--fg-dim);
    text-align: left;
    position: relative;
  }
  .row:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .row.active {
    background: var(--bg-active);
    color: var(--fg-strong);
  }
  .row.active::before {
    content: "";
    position: absolute;
    left: -8px;
    top: 5px;
    bottom: 5px;
    width: 3px;
    border-radius: 0 2px 2px 0;
    background: var(--accent);
  }
  .row.unread {
    color: var(--fg-strong);
    font-weight: 650;
  }
  .row.quiet {
    color: var(--fg-muted);
  }
  .num {
    width: 18px;
    flex: none;
    text-align: right;
    padding-right: 4px;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 400;
    color: var(--fg-muted);
  }
  .hash {
    width: 12px;
    flex: none;
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    font-weight: 400;
    color: var(--fg-muted);
  }
  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tag {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 400;
    color: var(--fg-muted);
  }
  .nick {
    padding-left: 16px;
  }
  .word {
    flex: none;
    font-size: var(--text-xs);
    font-weight: 400;
    color: var(--fg-muted);
  }
  .dot {
    flex: none;
    width: 6px;
    height: 6px;
    margin-right: 4px;
    border-radius: 50%;
    background: var(--fg-dim);
  }
  .row.someone {
    color: var(--fg-muted);
    gap: 6px;
  }
  /* channels / direct messages within a network */
  .sub {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 24px;
    margin: 10px 0 2px;
    padding: 0 6px 0 12px;
    font-size: var(--text-xs, 11px);
    font-weight: 600;
    color: var(--fg-muted);
  }
  .sub-add {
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
    transition: opacity var(--dur-quick) var(--ease-settle);
  }
  .net:hover .sub-add,
  .sub-add:focus-visible {
    opacity: 1;
  }
  .sub-add:hover {
    background: var(--bg-hover);
    color: var(--fg);
  }
  /* Section labels are lowercase (REDESIGN §1); the group keeps its name. */
  .divider {
    width: 100%;
    text-transform: lowercase;
    display: flex;
    align-items: center;
    gap: 6px;
    height: 22px;
    margin-top: 2px;
    padding: 0 4px 0 22px;
    border: 0;
    background: transparent;
    font-size: var(--text-sm);
    color: var(--fg-muted);
    text-align: left;
  }
  button.divider {
    padding-left: 8px;
  }
  .divider .line {
    flex: 1;
    height: 1px;
    background: var(--border);
  }
  .caret {
    display: inline-flex;
    width: 14px;
    transition: transform var(--dur-quick) var(--ease-settle);
  }
  .caret.folded {
    transform: rotate(-90deg);
  }

  /* ---- pending joins ---- */
  .pending {
    margin: 16px 4px 0;
  }
  .pending h2 {
    margin: 0 4px 6px;
  }
  .pj {
    padding: 8px 10px;
    border-radius: var(--radius);
    border: 1px dashed var(--border-strong);
    font-size: var(--text-sm);
  }
  .pj-main {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .pj-main :global(.icon) {
    color: var(--rain);
  }
  .pj-fp {
    margin-top: 4px;
    font-size: var(--text-xs);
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
    color: var(--link);
  }
</style>
