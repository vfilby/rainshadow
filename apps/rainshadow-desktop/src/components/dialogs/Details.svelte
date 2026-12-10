<!--
  Details (REDESIGN §6, trust P5): replaces the channel settings entry point. Tabs:
  Who sees what (a matrix with sentences, dots never alone; the tag; how long things last;
  add someone) · Members (compared marks, C18) · Files (expiry) · Settings (unchanged).
  Works for channels and direct conversations (no Settings tab there).
-->
<script lang="ts">
  import { bufferKey, humanSize, type BufferRef, type EncryptionDto, type MemberDto } from "../../lib/api";
  import * as copy from "../../lib/copy/trust";
  import { comparedOf, fpGroups, splitTag } from "../../lib/flows";
  import { dayLabel, hhmm, nickColorVar } from "../../lib/format";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import ChannelSettings from "./ChannelSettings.svelte";
  import Tabs from "./Tabs.svelte";

  let { buffer, initial = "who" }: { buffer: BufferRef; initial?: string } = $props();
  const app = useApp();

  const view = $derived(app.view(bufferKey(buffer)));
  const net = $derived(buffer.kind === "status" ? undefined : app.net(buffer.network));
  const network = $derived(net?.name ?? "the network");
  const server = $derived(net?.server_url.replace(/^https?:\/\//, "") ?? "the server");
  const ttl = $derived(app.servers.find((s) => s.url === net?.server_url)?.ttl_secs ?? null);
  const title = $derived(view?.dto.title ?? "");
  const parts = $derived(splitTag(title));
  const kind = $derived<copy.ChannelKind>(
    buffer.kind === "query" ? "direct" : view?.dto.closed ? "closed" : view?.dto.invite_only ? "invite" : "open",
  );

  let members = $state<MemberDto[]>([]);
  let everyone = $state<MemberDto[]>([]);
  let enc = $state<EncryptionDto | null>(null);
  let error = $state<string | null>(null);
  let comparing = $state<string | null>(null);
  let leaving = $state(false);
  // svelte-ignore state_referenced_locally
  let tab = $state(initial === "settings" && buffer.kind !== "channel" ? "who" : initial);

  async function load() {
    if (buffer.kind === "status") return;
    try {
      const [m, all] = await Promise.all([app.backend.names(buffer), app.backend.names({ kind: "network", network: buffer.network })]);
      members = m.sort((a, b) => Number(b.is_me) - Number(a.is_me) || Number(b.op) - Number(a.op) || a.nick.localeCompare(b.nick));
      everyone = all;
    } catch (e) {
      error = errText(e);
    }
  }
  $effect(() => {
    void app.members[bufferKey(buffer)]; // re-query on members_changed
    void load();
  });
  $effect(() => {
    void app.backend
      .encryptionStatus()
      .then((s) => (enc = s))
      .catch(() => (enc = null));
  });

  const others = $derived(everyone.filter((m) => !members.some((x) => x.id === m.id)).map((m) => m.nick));
  const names = $derived(members.map((m) => (m.is_me ? "you" : m.nick)));
  const rows = $derived(copy.whoSeesWhat({ kind, network, server, members: names, others }));
  const contrast = $derived(copy.otherKind(kind, parts.name, network));
  const files = $derived((view?.lines ?? []).filter((l) => l.file));
  const kindWord = $derived(
    kind === "closed" ? "closed channel" : kind === "invite" ? "invite-only channel" : kind === "open" ? "open channel" : "direct conversation",
  );
  const subtitle = $derived(`${kindWord} on ${network} · ${members.length} ${members.length === 1 ? "member" : "members"}`);
  const tabs = $derived([
    { id: "who", label: "Who sees what" },
    { id: "members", label: `Members (${members.length})` },
    { id: "files", label: `Files (${files.length})` },
    ...(buffer.kind === "channel" ? [{ id: "settings", label: "Settings" }] : []),
  ]);

  async function markCompared(m: MemberDto, on: boolean) {
    if (buffer.kind === "status") return;
    await app.shell.setCompared(buffer.network, m, on);
    comparing = null;
    await load();
  }

  async function leave() {
    try {
      await app.backend.part(buffer, null);
      app.close();
    } catch (e) {
      error = errText(e);
    }
  }

  function expiry(ts: number): string {
    const until = ts + (ttl ?? 14 * 86_400) * 1000;
    const d = new Date(until).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
    return until > Date.now() ? `on the server until ${d}` : `gone from the server on ${d}`;
  }
</script>

{#snippet head()}
  <Tabs {tabs} bind:value={tab} prefix="details" label="Details" />
{/snippet}

{#snippet note()}
  or type
  {#if buffer.kind === "channel"}<code>/invite &lt;nick&gt;</code>{/if}
  <code>/names</code>
  <code>/privacy</code>
{/snippet}

<Dialog
  title={parts.name}
  titleTag={parts.tag}
  {subtitle}
  onclose={() => app.close()}
  testid="details-dialog"
  width={920}
  {head}
  {note}
>
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}

  {#if tab === "who"}
    <div class="who" role="tabpanel" id="details-panel-who" aria-labelledby="details-tab-who" data-testid="details-who">
      <div class="main">
        <table class="matrix">
          <thead>
            <tr>
              <th scope="col">Who</th>
              {#each copy.matrixColumns as c (c)}<th scope="col">{c}</th>{/each}
            </tr>
          </thead>
          <tbody>
            {#each rows as r (r.who)}
              <tr>
                <th scope="row"><b>{r.who}</b><span>{r.names}</span></th>
                {#each r.cells as c, i (i)}
                  <td><span class="dot {c.reach}" aria-hidden="true"></span><span class="sr-only">{copy.reachWord[c.reach]}: </span>{c.text}</td>
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
        <div class="legend">
          <span><span class="dot yes" aria-hidden="true"></span> {copy.reachWord.yes}</span>
          <span><span class="dot partly" aria-hidden="true"></span> {copy.reachWord.partly}</span>
          <span><span class="dot no" aria-hidden="true"></span> {copy.reachWord.no}</span>
          <span class="spacer"></span>
          <span>see SPEC §13 ·</span>
          <button class="linkish" onclick={() => buffer.kind !== "status" && app.open({ kind: "privacy", network: buffer.network })} data-testid="open-privacy"
            >What the server sees →</button
          >
        </div>
        {#if contrast}
          <p class="contrast"><b>{contrast.lead}</b>{contrast.rest}</p>
        {/if}
      </div>
      <aside>
        {#if parts.tag}
          <h3>Its tag</h3>
          <p class="tagrow"><span class="tag mono">{parts.tag}</span> <span class="muted">same for every member</span></p>
          <p class="small">{copy.tagExplain(parts.name)}</p>
        {/if}
        <h3>How long things last</h3>
        <dl class="lasts">
          {#each copy.lasts(ttl, !!enc?.encrypted) as [k, v] (k)}<dt>{k}</dt><dd>{v}</dd>{/each}
        </dl>
        {#if buffer.kind === "channel"}
          <div class="add">
            <h3>Add someone</h3>
            <p class="small">{copy.addSomeone(parts.name)}</p>
            <button class="btn primary" onclick={() => app.open({ kind: "invite_to_channel", channel: buffer })} data-testid="details-add">Add to {parts.name}…</button>
          </div>
        {/if}
      </aside>
    </div>
  {:else if tab === "members"}
    <div role="tabpanel" id="details-panel-members" aria-labelledby="details-tab-members">
      <p class="lead">{copy.kindSentence(kind, network, members.length)} {copy.noHistoryForNewcomers}</p>
      <ul class="people" data-testid="details-members">
        {#each members as m (m.id)}
          {@const c = comparedOf(m)}
          <li>
            <div class="person">
              <b style:color={nickColorVar(m.nick)}>{m.op ? "@" : ""}{m.nick}</b>
              {#if m.is_me}<span class="muted">you</span>{/if}
              <span class="fpline mono">{m.fingerprint}</span>
            </div>
            {#if !m.is_me}
              <span class="mark {c.state}" data-testid="compared-{m.nick}">
                {#if c.state === "yes"}compared{c.ms ? ` ${dayLabel(c.ms).toLowerCase()}` : ""}{:else if c.state === "changed"}key changed since you compared{:else}not compared{/if}
              </span>
              <button class="btn" onclick={() => (comparing = comparing === m.id ? null : m.id)} aria-expanded={comparing === m.id}
                >{c.state === "yes" ? "Compared…" : "Compare…"}</button
              >
            {/if}
          </li>
          {#if comparing === m.id}
            <li class="comparebox">
              <p class="small">{c.state === "changed" ? copy.compared.changed(m.nick) : copy.compared.how(m.nick)}</p>
              <div class="fp mono">{#each fpGroups(m.fingerprint) as g, i (i)}<span class="g">{g}</span>{" "}{/each}</div>
              <p class="small">{copy.compared.explain}</p>
              <div class="btns">
                {#if c.state === "yes"}
                  <button class="btn" onclick={() => markCompared(m, false)}>Forget the mark</button>
                {:else}
                  <button class="btn primary" onclick={() => markCompared(m, true)} data-testid="mark-compared">We compared, it matches</button>
                {/if}
              </div>
            </li>
          {/if}
        {/each}
      </ul>
    </div>
  {:else if tab === "files"}
    <div role="tabpanel" id="details-panel-files" aria-labelledby="details-tab-files">
      {#if files.length === 0}
        <p class="empty display">No files shared here yet.</p>
        <p class="small center">Files go to {server} sealed, stay there {copy.retention(ttl)}, and are kept on this Mac once you open them.</p>
      {:else}
        <ul class="files">
          {#each [...files].reverse() as l (l._k)}
            <li>
              <span class="fname">{l.file!.name}</span>
              <span class="mono muted">{humanSize(l.file!.size)}</span>
              <span class="muted">{l.nick} · {dayLabel(l.ts_ms).toLowerCase()} {hhmm(l.ts_ms)}</span>
              <span class="exp">{expiry(l.ts_ms)}{l.file!.cached ? " · kept on this Mac" : ""}</span>
            </li>
          {/each}
        </ul>
        <p class="small">Only files in the history loaded on this Mac are listed.</p>
      {/if}
    </div>
  {:else if tab === "settings" && buffer.kind === "channel"}
    <div role="tabpanel" id="details-panel-settings" aria-labelledby="details-tab-settings">
      <ChannelSettings channel={buffer} onsaved={() => app.close()} />
    </div>
  {/if}

  {#snippet actions()}
    {#if buffer.kind === "channel"}
      {#if leaving}
        <span class="confirm">Leave {parts.name}?{kind === "closed" ? " Someone has to add you back." : ""}</span>
        <button class="btn" onclick={() => (leaving = false)}>Stay</button>
        <button class="btn danger" onclick={leave} data-testid="details-leave-confirm">Leave</button>
      {:else}
        <button class="btn" onclick={() => (leaving = true)} data-testid="details-leave">Leave {parts.name}…</button>
      {/if}
    {:else}
      <button class="btn" onclick={() => app.close()}>Done</button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .who {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 260px;
    gap: 28px;
    padding-top: 6px;
  }
  .matrix {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-md);
  }
  .matrix thead th {
    padding: 4px 10px 10px 0;
    text-align: left;
    vertical-align: bottom;
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--fg-muted);
    border-bottom: 1px solid var(--border);
  }
  .matrix tbody th {
    text-align: left;
    font-weight: 400;
    display: flex;
    flex-direction: column;
    padding: 12px 10px 12px 0;
  }
  .matrix tbody th span {
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .matrix td {
    position: relative;
    padding: 12px 10px 12px 18px;
    vertical-align: top;
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
  .matrix tbody tr {
    border-bottom: 1px solid var(--border);
  }
  .matrix td .dot {
    position: absolute;
    left: 0;
    top: 16px;
  }
  .dot {
    display: inline-block;
    width: 9px;
    height: 9px;
    border-radius: 50%;
    border: 1.5px solid;
  }
  .dot.yes {
    background: var(--sage);
    border-color: var(--sage);
  }
  .dot.partly {
    border-color: var(--accent);
    background: linear-gradient(90deg, var(--accent) 50%, transparent 50%);
  }
  .dot.no {
    border-color: var(--fg-muted);
  }
  .legend {
    display: flex;
    align-items: center;
    gap: 16px;
    margin: 10px 0 14px;
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .legend .spacer {
    flex: 1;
  }
  .linkish {
    border: 0;
    background: none;
    padding: 0;
    color: var(--link);
    text-decoration: underline;
    text-underline-offset: 2px;
    min-height: 24px;
  }
  .contrast {
    margin: 0;
    padding: 12px 16px;
    border-radius: var(--radius-lg);
    background: var(--bg-sunk);
    color: var(--fg-dim);
  }
  .contrast b {
    color: var(--fg-strong);
  }
  aside h3 {
    margin: 4px 0 6px;
    font-size: 14px;
    font-weight: 600;
    color: var(--fg-strong);
  }
  aside > h3:not(:first-child) {
    margin-top: 18px;
  }
  .tagrow {
    margin: 0 0 4px;
  }
  .tag {
    display: inline-block;
    padding: 2px 8px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius);
    font-size: 16px;
    font-weight: 600;
    color: var(--fg-strong);
  }
  .small {
    margin: 4px 0;
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
  .lasts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 4px 14px;
    margin: 0;
    font-size: var(--text-sm);
  }
  .lasts dt {
    color: var(--fg-muted);
  }
  .lasts dd {
    margin: 0;
  }
  .add {
    margin-top: 18px;
    padding: 14px 16px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
  }
  .add h3 {
    margin-top: 0;
  }
  .add .btn {
    margin-top: 8px;
  }
  .lead {
    margin: 6px 0 12px;
    color: var(--fg-dim);
  }
  .people,
  .files {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .people li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 0;
    border-bottom: 1px solid var(--border);
  }
  .person {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .fpline {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--fg-muted);
    font-size: var(--text-xs);
  }
  .mark {
    font-size: var(--text-sm);
    color: var(--fg-muted);
  }
  .mark.yes {
    color: var(--sage);
  }
  .mark.changed {
    color: var(--danger);
    font-weight: 600;
  }
  .people li.comparebox {
    display: block;
    padding: 12px 14px;
    background: var(--bg-sunk);
    border-radius: var(--radius-lg);
  }
  .fp {
    margin: 6px 0;
    font-size: 20px;
    font-weight: 600;
    max-width: 24ch;
    color: var(--fg-strong);
  }
  .g {
    white-space: nowrap;
    margin-right: 0.4em;
  }
  .btns {
    display: flex;
    gap: 8px;
  }
  .files li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 2px 12px;
    padding: 8px 0;
    border-bottom: 1px solid var(--border);
  }
  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .exp {
    color: var(--fg-dim);
    font-size: var(--text-sm);
    text-align: right;
  }
  .muted {
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .empty {
    margin: 30px 0 6px;
    text-align: center;
    font-size: 20px;
    color: var(--fg-dim);
  }
  .center {
    text-align: center;
  }
  .confirm {
    align-self: center;
    color: var(--fg-dim);
  }
  @media (max-width: 900px) {
    .who {
      grid-template-columns: 1fr;
    }
  }
</style>
