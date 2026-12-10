<!--
  Who can read (trust P4; REDESIGN §2.3), the right column's panel (⌘⇧L). Replaces the bare
  nick list: a header sentence, the members with when they arrived and whether *you* compared
  fingerprints, then who else could know something (rest of the network, earlier members,
  the server) and a link to What the server sees. Click a member for fingerprint, compare,
  message, op and removal (same actions as before).
-->
<script lang="ts">
  import { bufferKey, sameBuffer, type BufferRef, type MemberDto } from "../lib/api";
  import { exMembers, kindSentence, noHistoryForNewcomers, retention, compared as comparedCopy, type ChannelKind } from "../lib/copy/trust";
  import { nickColorVar } from "../lib/format";
  import { errText } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import { whenText } from "../lib/state/shell";
  import Icon from "./Icon.svelte";

  let { buffer }: { buffer: BufferRef } = $props();
  const app = useApp();
  const shell = app.shell;

  const members = $derived(
    [...(app.members[bufferKey(buffer)] ?? [])].sort(
      (a, b) => Number(b.is_me) - Number(a.is_me) || Number(b.op) - Number(a.op) || a.nick.toLowerCase().localeCompare(b.nick.toLowerCase()),
    ),
  );
  const net = $derived(buffer.kind === "status" ? undefined : app.net(buffer.network));
  const view = $derived(app.view(bufferKey(buffer)));
  const title = $derived(view?.dto.title ?? "the channel");
  const kind = $derived<ChannelKind>(
    buffer.kind === "query" ? "direct" : view?.dto.closed ? "closed" : view?.dto.invite_only ? "invite" : "open",
  );
  const netMembers = $derived(buffer.kind === "status" ? [] : (app.members[bufferKey({ kind: "network", network: buffer.network })] ?? []));
  const rest = $derived(netMembers.filter((m) => !members.some((x) => x.id === m.id)).map((m) => m.nick));
  const server = $derived(net?.server_url.replace(/^\w+:\/\//, "") ?? "the server");
  const ttl = $derived(app.servers.find((s) => s.url === net?.server_url)?.ttl_secs);

  let open = $state<string | null>(null);
  /** Member whose removal is being confirmed, from the channel or the whole network. */
  let kicking = $state<string | null>(null);
  let kickScope = $state<"channel" | "network">("channel");
  let reason = $state("");
  /** I created this channel: core lets the creator kick even without op. */
  let iCreated = $state(false);

  $effect(() => {
    const b = buffer;
    iCreated = false;
    if (b.kind === "status") return;
    void app.networkMembers(b.network).catch(() => {});
    if (b.kind !== "channel") return;
    void app.backend
      .listChannels(b.network)
      .then((cs) => {
        if (buffer === b) iCreated = cs.some((c) => !!c.buffer && sameBuffer(c.buffer, b) && c.i_created);
      })
      .catch(() => {});
  });
  const canKick = $derived(buffer.kind === "channel" && (!!net?.i_am_op || iCreated));

  /** "sees from 21:20": core's join time when it has one (C16), else the join/add line we hold. */
  function seesFrom(m: MemberDto): string | null {
    const core = (m as MemberDto & { joined_ms?: number | null }).joined_ms;
    if (core) return `sees from ${whenText(core)}`;
    const re = new RegExp(`(^|\\s)${m.nick.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}( joined| has joined|\\.|$)|added ${m.nick}\\b|you have created`, "i");
    const l = view?.lines.find((x) => x.kind === "notice" && re.test(x.text) && (m.is_me || !/you have created/.test(x.text)));
    if (!l) return null;
    if (/you have created/.test(l.text)) return `made this channel · ${whenText(l.ts_ms)}`;
    return `sees from ${whenText(l.ts_ms)}`;
  }

  function restText(k: ChannelKind): string {
    switch (k) {
      case "closed":
        return "Can't see the name, topic, members or anything said. May notice that someone got an invitation, and when, but not to what.";
      case "invite":
        return `Can see ${title} is listed, its topic and who is in it. Only a member can add them; they'd read from then on.`;
      case "open":
        return `Can see ${title} is listed, its topic and who joins. Anyone can join and read from then on, nothing earlier.`;
      case "direct":
        return "Can't tell this conversation exists, only that an invitation went to someone, and when.";
    }
  }

  async function kick(m: MemberDto) {
    if (buffer.kind === "status") return;
    const b = buffer;
    const r = reason.trim() || null;
    if (kickScope === "network") await act(() => app.backend.kickFromNetwork(b.network, m.nick, r), `Removed ${m.nick} from ${net?.name}`, `/network kick ${m.nick}${r ? ` ${r}` : ""}`);
    else if (b.kind === "channel") await act(() => app.backend.kick(b, m.nick, r), `Removed ${m.nick} from ${title}`, `/kick ${m.nick}${r ? ` ${r}` : ""}`);
    kicking = null;
    reason = "";
  }

  async function act(fn: () => Promise<unknown>, done?: string, command?: string) {
    try {
      await fn();
      open = null;
      if (done && command) shell.echo(done, command);
    } catch (e) {
      app.toast(errText(e));
    }
  }

  async function query(m: MemberDto) {
    if (buffer.kind === "status") return;
    const network = buffer.network;
    await act(async () => app.goTo(await app.backend.openQuery(network, m.nick)));
  }
</script>

<aside class="who scroll" aria-label="Who can read {title}" data-testid="nicklist">
  <header>
    <h2>Who can read {title}</h2>
    <p class="lead">{net ? kindSentence(kind, net.name, members.length) : ""}</p>
    <button class="icon-btn close" aria-label="Close (⌘⇧L)" title="Close (⌘⇧L)" onclick={() => (shell.whoOpen = false)}><Icon name="close" size={14} /></button>
  </header>

  <ul aria-label="Members">
    {#each members as m (m.id)}
      {@const cmp = buffer.kind === "status" ? "no" : shell.comparedOf(buffer.network, m)}
      {@const from = seesFrom(m)}
      <li>
        <button
          class="member"
          aria-expanded={open === m.id}
          onclick={() => {
            open = open === m.id ? null : m.id;
            kicking = null;
          }}
          data-testid="nick-{m.nick}"
        >
          <span class="l1">
            <span class="op" title={m.op ? "op" : undefined}>{m.op ? "@" : ""}</span>
            <span class="nick" class:me={m.is_me} style:color={nickColorVar(m.nick)}>{m.nick}</span>
            {#if app.settings.dev_mode}<span class="dfp" title={m.fingerprint} data-testid="nick-fp">{m.fingerprint.replace(/\s+/g, "").slice(0, 8)}</span>{/if}
            <span class="state" class:yes={cmp === "yes"} class:changed={cmp === "changed"}>
              {#if m.is_me}you{:else if cmp === "yes"}<Icon name="check" size={12} />{comparedCopy.mark}{:else if cmp === "changed"}key changed{:else}{comparedCopy.never}{/if}
            </span>
          </span>
          {#if from}<span class="l2">{from}</span>{/if}
        </button>
        {#if open === m.id}
          <div class="pop" role="group" aria-label="About {m.nick}">
            <div class="label">fingerprint</div>
            <div class="fp">{m.fingerprint}</div>
            {#if !m.is_me && buffer.kind !== "status"}
              {#if cmp === "changed"}
                <p class="warn">{comparedCopy.changed(m.nick)}</p>
              {:else if cmp === "no"}
                <p class="small muted">{comparedCopy.how(m.nick)}</p>
              {:else}
                <p class="small muted">{comparedCopy.explain}</p>
              {/if}
            {/if}
            <div class="row">
              {#if !m.is_me && buffer.kind !== "status"}
                {@const network = buffer.network}
                {#if cmp === "yes"}
                  <button class="btn" onclick={() => void shell.setCompared(network, m, false)}>Unmark</button>
                {:else}
                  <button class="btn" onclick={() => void shell.setCompared(network, m, true)} data-testid="mark-compared-{m.nick}">They match: mark compared</button>
                {/if}
                <button class="btn" onclick={() => query(m)}>Message</button>
              {/if}
              {#if net?.i_am_op && !m.is_me && buffer.kind !== "status"}
                {@const network = buffer.network}
                <button class="btn" onclick={() => act(() => app.backend.setOp(network, m.nick, !m.op), m.op ? `${m.nick} is no longer an op` : `${m.nick} is an op now`, `/${m.op ? "deop" : "op"} ${m.nick}`)}
                  >{m.op ? "Deop" : "Op"}</button
                >
              {/if}
              {#if canKick && !m.is_me && kicking !== m.id}
                <button class="btn danger" onclick={() => ((kicking = m.id), (kickScope = "channel"))} data-testid="kick-{m.nick}">Remove from {title}…</button>
              {/if}
              {#if net?.i_am_op && !m.is_me && kicking !== m.id}
                <button class="btn danger" onclick={() => ((kicking = m.id), (kickScope = "network"))} data-testid="network-kick-{m.nick}">Remove from {net.name}…</button>
              {/if}
            </div>
            {#if kicking === m.id && kickScope === "network"}
              <form class="confirm" onsubmit={(e) => { e.preventDefault(); void kick(m); }} data-testid="network-kick-confirm">
                <p class="small">
                  Remove <b>{m.nick}</b> from the whole network <b>{net?.name}</b>? They leave every channel and
                  conversation in it, and the network's keys change so they can't read or write anything new. What they
                  already saw stays with them.
                </p>
                <input class="input" bind:value={reason} placeholder="reason (optional, shown to the network)" aria-label="Removal reason" maxlength="390" />
                <div class="row">
                  <button type="button" class="btn ghost" onclick={() => (kicking = null)}>Cancel</button>
                  <button type="submit" class="btn danger" data-testid="network-kick-go">Remove {m.nick}</button>
                </div>
              </form>
            {:else if kicking === m.id && buffer.kind === "channel"}
              <form class="confirm" onsubmit={(e) => { e.preventDefault(); void kick(m); }} data-testid="kick-confirm">
                <p class="small">
                  Remove <b>{m.nick}</b> from {title}? Everyone in it sees who removed them. Nothing after this reaches
                  {m.nick}; what they saw before stays with them.
                </p>
                <input class="input" bind:value={reason} placeholder="reason (optional, shown to the channel)" aria-label="Kick reason" maxlength="390" />
                <div class="row">
                  <button type="button" class="btn ghost" onclick={() => (kicking = null)}>Cancel</button>
                  <button type="submit" class="btn danger" data-testid="kick-go">Remove {m.nick}</button>
                </div>
              </form>
            {/if}
          </div>
        {/if}
      </li>
    {/each}
  </ul>

  <section class="blocks">
    {#if net}
      <div class="block">
        <h3>Rest of {net.name}{#if rest.length}<span class="names">{rest.join(", ")}</span>{/if}</h3>
        <p>{restText(kind)}</p>
      </div>
      {#if kind !== "direct"}
        <div class="block">
          <h3>Earlier members</h3>
          <p>{exMembers}</p>
        </div>
      {/if}
      <div class="block">
        <h3>The server<span class="names mono">{server}</span></h3>
        <p>
          Sees sealed blobs, their rough size and timing. Never names or text. Can tell which devices fetch the same
          mailboxes, so it could guess that {members.length} devices share a group.
        </p>
      </div>
      <button class="more" onclick={() => app.open({ kind: "privacy", network: net.id })} data-testid="what-server-sees">
        What the server sees, in full <Icon name="forward" size={12} />
      </button>
    {/if}
  </section>

  <footer>
    <p>{noHistoryForNewcomers} Messages and files leave the server after {retention(ttl)}.</p>
  </footer>
</aside>

<style>
  .who {
    display: flex;
    flex-direction: column;
    padding: 14px 14px 12px;
    background: var(--bg);
  }
  header {
    position: relative;
    padding-right: 24px;
  }
  h2 {
    margin: 0;
    font-size: var(--text-md);
    font-weight: 600;
    color: var(--fg-strong);
  }
  .lead {
    margin: 4px 0 10px;
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
  .close {
    position: absolute;
    top: -4px;
    right: -6px;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .member {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 5px 6px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
  }
  .member:hover,
  .member[aria-expanded="true"] {
    background: var(--bg-hover);
  }
  .l1 {
    display: flex;
    align-items: baseline;
    gap: 2px;
  }
  .op {
    width: 14px;
    flex: none;
    font-family: var(--font-mono);
    color: var(--accent);
  }
  .nick {
    font-weight: 600;
  }
  .nick.me {
    font-weight: 700;
  }
  .dfp {
    margin-left: 6px;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--fg-muted);
  }
  .state {
    margin-left: auto;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: var(--text-xs);
    color: var(--fg-muted);
  }
  .state.yes {
    color: var(--sage);
  }
  .state.changed {
    color: var(--danger);
    font-weight: 600;
  }
  .l2 {
    padding-left: 16px;
    font-size: var(--text-sm);
    color: var(--fg-muted);
  }
  .pop {
    margin: 2px 0 8px;
    padding: 10px 12px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border);
    background: var(--bg-raised);
    box-shadow: var(--elev-1);
  }
  .label {
    font-size: var(--text-xs);
    color: var(--fg-muted);
  }
  .fp {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    word-break: break-word;
    color: var(--fg);
  }
  .small {
    font-size: var(--text-sm);
  }
  .warn {
    color: var(--danger);
    font-size: var(--text-sm);
    font-weight: 600;
  }
  .row {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .confirm {
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .confirm p {
    margin: 0;
  }
  .blocks {
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--border);
  }
  .block h3 {
    margin: 0 0 2px;
    font-size: var(--text-md);
    font-weight: 600;
    color: var(--fg);
  }
  .names {
    margin-left: 6px;
    font-weight: 400;
    font-size: var(--text-sm);
    color: var(--fg-muted);
  }
  .block p {
    margin: 0 0 12px;
    font-size: var(--text-sm);
    color: var(--fg-dim);
  }
  .more {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    border: 0;
    background: none;
    padding: 0;
    color: var(--link);
    font-size: var(--text-sm);
  }
  footer {
    margin-top: auto;
    padding-top: 16px;
  }
  footer p {
    margin: 0;
    padding: 10px 12px;
    border-radius: var(--radius-lg);
    background: var(--bg-sunk);
    font-size: var(--text-sm);
    color: var(--fg-dim);
  }
</style>
