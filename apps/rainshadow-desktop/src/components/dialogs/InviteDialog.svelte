<!--
  Invite someone to a network (REDESIGN §7, audit P4, trust P7). Three steps:
  (1) Who is it for? A local note (C20) and three plain facts; nothing is minted until
      "Create invite link" (audit U2).
  (2) Send and confirm: Copy the link | read them your fingerprint, side by side, so the link
      and the code obviously travel separately; then the path (request arrives as "granny" →
      compare → mark compared, C18).
  (3) Invites: note, made, used / not used, Revoke (C9).
-->
<script lang="ts">
  import { keys } from "../../lib/platform";
  import { onMount } from "svelte";
  import { copySecret, SECRET_CLEAR_SECS, type InviteDto, type MemberDto } from "../../lib/api";
  import * as copy from "../../lib/copy/trust";
  import { fpGroups, madeAt } from "../../lib/flows";
  import { hhmm, nickColorVar } from "../../lib/format";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import Icon from "../Icon.svelte";

  type Invite = InviteDto & { note?: string | null };

  // mintFor: /network invite <note> skips step 1 and mints straight away for that note.
  let { network, initial = "who", mintFor }: { network: string; initial?: "who" | "list"; mintFor?: string } = $props();
  const app = useApp();
  const net = $derived(app.net(network));

  // svelte-ignore state_referenced_locally
  let step = $state<"who" | "send" | "list">(initial);
  // svelte-ignore state_referenced_locally
  let note = $state(mintFor ?? "");
  let link = $state<string | null>(null);
  let madeMs = $state(0);
  let mine = $state<Invite | null>(null);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let copied = $state(false);
  let invites = $state<Invite[]>([]);
  let field: HTMLTextAreaElement | undefined = $state();
  let before = new Set<string>();
  let arrived = $state<MemberDto | null>(null);
  let arrivedMs = $state(0);
  let compared = $state<"no" | "yes" | "mismatch">("no");

  const who = $derived(note.trim() || "them");
  const title = $derived(
    step === "list" ? `Invites for ${net?.name ?? "network"}` : step === "send" && note.trim() ? `Invite ${note.trim()} to ${net?.name}` : `Invite someone to ${net?.name ?? "network"}`,
  );
  const unused = $derived(invites.filter((i) => !i.used).length);

  async function refreshInvites() {
    try {
      invites = ((await app.backend.invites(network)) as Invite[]).sort((a, b) => b.created_ms - a.created_ms);
    } catch {
      invites = [];
    }
  }

  onMount(() => {
    if (note.trim()) void mint();
    else void refreshInvites();
  });

  async function mint(e?: SubmitEvent) {
    e?.preventDefault();
    error = null;
    busy = true;
    try {
      before = new Set((await app.backend.names({ kind: "network", network }).catch(() => [] as MemberDto[])).map((m) => m.id));
      link = note.trim() ? await app.backend.createInviteWithNote(network, note.trim()) : await app.backend.createInvite(network);
      madeMs = Date.now();
      await refreshInvites();
      mine = invites.find((i) => !i.used && Math.abs(i.created_ms - madeMs) < 60_000) ?? invites[0] ?? null;
      copied = false;
      arrived = null;
      compared = "no";
      step = "send";
    } catch (err) {
      error = errText(err);
    } finally {
      busy = false;
    }
  }

  async function copyLink() {
    if (!link) return;
    copied = await copySecret(app.backend, link);
    if (!copied) {
      field?.select();
      error = `Couldn't reach the clipboard; the link is selected, press ${keys("⌘C")}.`;
    }
  }

  async function revoke(id: string) {
    try {
      await app.backend.revokeInvite(network, id);
      await refreshInvites();
      if (mine?.id === id) {
        mine = null;
        link = null;
        step = "list";
      }
    } catch (e) {
      app.toast(errText(e));
    }
  }

  // step 2: watch for the request to arrive (local calls only; the core admits on its own)
  $effect(() => {
    if (step !== "send" || arrived || !mine) return;
    const id = mine.id;
    const check = async () => {
      await refreshInvites();
      if (!invites.find((i) => i.id === id)?.used) return;
      const ms = await app.backend.names({ kind: "network", network }).catch(() => [] as MemberDto[]);
      arrived = ms.find((m) => !m.is_me && !before.has(m.id)) ?? null;
      arrivedMs = Date.now();
    };
    const t = setInterval(check, 2000);
    void check();
    return () => clearInterval(t);
  });

  async function markCompared() {
    if (!arrived) return;
    await app.shell.setCompared(network, arrived, true);
    compared = "yes";
  }

  // where we are on the inviter's path (0-based): made, sent, arrived, compare, marked
  const at = $derived(!link ? 0 : !copied && !arrived ? 1 : !arrived ? 2 : compared === "yes" ? 5 : 3);
  const steps = $derived(copy.inviterSteps(arrived?.nick ?? who, net?.server_url.replace(/^https?:\/\//, "") ?? "the server"));
</script>

{#snippet stepbar()}
  {#if step !== "list"}
    <ol class="stepbar" aria-label="Steps">
      {#each ["Who", "Send and confirm", "They're admitted"] as s, i (i)}
        {@const n = step === "who" ? 0 : arrived ? 2 : 1}
        <li class:done={i < n} class:now={i === n} aria-current={i === n ? "step" : undefined}>{i + 1} · {s}</li>
      {/each}
    </ol>
  {/if}
{/snippet}

{#snippet note_()}
  {#if step === "list"}
    or type <code>/network invites</code>
  {:else if step === "send" && link && !arrived}
    <button class="btn ghost revoke" onclick={() => mine && revoke(mine.id)} disabled={!mine}>Revoke this link</button>
  {:else}
    or type <code>/network invite{note.trim() ? ` ${note.trim()}` : ""}</code>
  {/if}
{/snippet}

<Dialog {title} onclose={() => app.close()} testid="invite-dialog" width={step === "who" ? 600 : 680} head={stepbar} note={note_}>
  {#if step === "who"}
    <form id="invite-who" onsubmit={mint} data-testid="invite-who">
      <p class="lead">Each invite is a one-time link for one person. You'll send it to them yourself, over something you already trust.</p>
      <label class="field">
        <span>Who is it for?</span>
        <input class="input big" bind:value={note} placeholder="scarlet" autocomplete="off" spellcheck="false" data-autofocus data-testid="invite-note" />
        <small>{copy.inviteNoteHelp(note.trim() || "them")}</small>
      </label>
      <ul class="facts">
        {#each copy.inviteFacts(who) as f (f.lead)}
          <li>
            <span class="ic" aria-hidden="true">{#if f.icon === "once"}1×{:else if f.icon === "key"}<Icon name="link" />{:else}<Icon name="moon" />{/if}</span>
            <span><b>{f.lead}</b><span>{f.rest}</span></span>
          </li>
        {/each}
      </ul>
      {#if error}<p class="error-text" role="alert">{error}</p>{/if}
    </form>
  {:else if step === "send" && link}
    {#if !arrived}
    <button class="btn copy" class:done={copied} onclick={copyLink} data-testid="copy-invite">
      {#if copied}<Icon name="check" /> Copied. Paste it to {who}{:else}<Icon name="link" /> Copy invite link{/if}
    </button>
    <div class="pair">
      <section>
        <p class="eyebrow">a · send the link</p>
        <h3>Over a channel you trust</h3>
        <p class="small">{copy.inviteSend.link}</p>
        <textarea
          class="linkbox mono"
          readonly
          rows="3"
          value={link}
          bind:this={field}
          onfocus={(e) => (e.currentTarget as HTMLTextAreaElement).select()}
          aria-label="Invite link"
          data-testid="invite-link"
        ></textarea>
        {#if app.backend.kind === "tauri"}
          <p class="small ok"><Icon name="check" size={14} /> Hidden from clipboard history; cleared in {SECRET_CLEAR_SECS / 60} minutes.</p>
        {/if}
      </section>
      <section>
        <p class="eyebrow">b · confirm it's you</p>
        <h3>Read them your fingerprint</h3>
        <div class="fp mono" data-testid="invite-fp" aria-label="Your fingerprint: {fpGroups(net?.my_fingerprint).join(', ')}">
          {#each fpGroups(net?.my_fingerprint) as g, i (i)}{#if i > 0}{" "}{/if}<span>{g}</span>{/each}
        </div>
        <p class="small">{copy.inviteSend.fingerprint(who)}</p>
      </section>
    </div>
    {/if}
    {#if error}<p class="error-text" role="alert">{error}</p>{/if}
    <ol class="path" aria-label="What happens next" data-testid="invite-path">
      {#each steps as s, i (i)}
        <li class:done={i < at} class:now={i === at}>
          <span class="dot" aria-hidden="true">{#if i < at}<Icon name="check" size={12} />{:else}{i + 1}{/if}</span>
          <span class="what"><b>{s.title}</b>{#if i === at || i === at + 1}<span>{s.body}</span>{/if}</span>
          <span class="when mono">{i === 0 ? hhmm(madeMs) : i === 1 && i < at ? "you" : i === 2 && arrived ? hhmm(arrivedMs) : i === at ? "now" : ""}</span>
          <span class="sr-only">{i < at ? "done" : i === at ? "current step" : "not yet"}</span>
        </li>
      {/each}
    </ol>
    {#if arrived && compared !== "yes"}
      <div class="compare" data-testid="invite-compare">
        <p class="small">{arrived.nick} reads you theirs. It should be:</p>
        <div class="fp big mono">
          {#each fpGroups(arrived.fingerprint) as g, i (i)}{#if i > 0}{" "}{/if}<span>{g}</span>{/each}
        </div>
        <p class="small">Then read {arrived.nick} yours: <span class="mono">{net?.my_fingerprint}</span></p>
        <div class="btns">
          <button class="btn primary" onclick={markCompared} data-testid="invite-matches">We compared, it matches</button>
          <button class="btn" onclick={() => app.close()}>Later</button>
          <button class="btn danger" onclick={() => (compared = compared === "mismatch" ? "no" : "mismatch")} aria-expanded={compared === "mismatch"}>It doesn't match…</button>
        </div>
        {#if compared === "mismatch"}
          <p class="mismatch" role="alert">
            Someone other than the person you sent it to may have used the link. Remove them with
            <code>/network kick {arrived.nick}</code> and send a new invite another way.
          </p>
        {/if}
      </div>
    {:else if !arrived}
      <p class="keep"><Icon name="moon" size={14} /> {copy.inviteSend.keepOpen(who)}</p>
    {/if}
  {:else}
    <div data-testid="invites-list">
      <p class="lead">{copy.invitesListLead}</p>
      {#if invites.length === 0}
        <p class="empty">No invites yet.</p>
      {:else}
        <table>
          <thead><tr><th scope="col">for</th><th scope="col">status</th><th><span class="sr-only">actions</span></th></tr></thead>
          <tbody>
            {#each invites as i (i.id)}
              <tr data-testid="invite-row">
                <td><b class:none={!i.note}>{i.note || "(no note)"}</b><span class="made">made {madeAt(i.created_ms)}</span></td>
                <td>
                  {#if i.used}
                    <span class="chip used"><Icon name="check" size={12} /> {copy.inviteUsed}</span>
                  {:else}
                    <span class="chip unused">{copy.inviteUnused}</span>
                  {/if}
                </td>
                <td class="act">
                  {#if !i.used}<button class="btn" onclick={() => revoke(i.id)} aria-label="Revoke the invite for {i.note || 'no note'}">Revoke</button>{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </div>
  {/if}
  {#snippet actions()}
    {#if step === "who"}
      {#if invites.length > 0}
        <button class="btn ghost" type="button" onclick={() => (step = "list")} data-testid="see-invites">Your invites ({unused} unused)</button>
      {/if}
      <button class="btn ghost" type="button" onclick={() => app.close()}>Cancel</button>
      <button class="btn primary" type="submit" form="invite-who" disabled={busy} data-testid="create-invite">{busy ? "Making…" : "Create invite link"} <kbd class="enter">↩</kbd></button>
    {:else if step === "send"}
      <button class="btn" onclick={() => (step = "list")} data-testid="see-invites">See all invites</button>
      <button class="btn primary" onclick={() => app.close()}>Done</button>
    {:else}
      <button
        class="btn"
        onclick={() => {
          note = "";
          link = null;
          step = "who";
        }}
        data-testid="invite-another">Invite someone else…</button
      >
      <button class="btn primary" onclick={() => app.close()}>Done</button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .stepbar {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 6px;
    margin: 10px 0 0;
    padding: 0;
    list-style: none;
  }
  .stepbar li {
    padding-top: 8px;
    border-top: 3px solid var(--border-strong);
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .stepbar li.done {
    border-top-color: var(--sage);
  }
  .stepbar li.now {
    border-top-color: var(--accent);
    color: var(--fg-strong);
    font-weight: 600;
  }
  .lead {
    margin: 4px 0 14px;
    color: var(--fg-dim);
  }
  .input.big {
    height: 36px;
    font-size: 14px;
  }
  .facts {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
    display: grid;
    gap: 12px;
  }
  .facts li {
    display: flex;
    gap: 12px;
  }
  .facts li > span:last-child {
    display: flex;
    flex-direction: column;
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
  .facts b {
    color: var(--fg);
    font-size: var(--text-md);
    font-weight: 500;
  }
  .ic {
    flex: none;
    width: 28px;
    height: 28px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: var(--radius);
    border: 1px solid var(--border-strong);
    background: var(--bg-sunk);
    color: var(--fg-dim);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }
  .enter {
    border: 0;
    background: none;
    color: inherit;
    padding: 0;
  }
  .copy {
    width: 100%;
    height: 38px;
    font-size: 14px;
    border-radius: var(--radius-lg);
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-fg);
  }
  .copy.done {
    background: var(--sage);
    border-color: var(--sage);
    color: var(--bg);
  }
  .pair {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
    margin-top: 14px;
  }
  .pair section {
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border);
    background: var(--bg-sunk);
    min-width: 0;
  }
  .eyebrow {
    margin: 0 0 4px;
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: var(--tracking-label);
    color: var(--accent);
  }
  h3 {
    margin: 0 0 6px;
    font-size: 14px;
    font-weight: 600;
    color: var(--fg-strong);
  }
  .small {
    margin: 4px 0;
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
  .ok :global(.icon) {
    color: var(--sage);
  }
  .linkbox {
    width: 100%;
    margin: 6px 0 2px;
    padding: 8px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    color: var(--fg-dim);
    font-size: var(--text-xs);
    word-break: break-all;
    resize: none;
  }
  .fp {
    display: grid;
    grid-template-columns: repeat(4, max-content);
    column-gap: 0.7em;
    margin: 4px 0 8px;
    font-size: 18px;
    line-height: 1.4;
    color: var(--fg-strong);
    user-select: text;
  }
  .fp.big {
    font-size: 22px;
    font-weight: 600;
  }
  .path {
    list-style: none;
    margin: 16px 0 0;
    padding: 0;
  }
  .path li {
    display: grid;
    grid-template-columns: 26px 1fr auto;
    gap: 12px;
    padding: 6px 0;
    color: var(--fg-muted);
  }
  .dot {
    width: 22px;
    height: 22px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    border: 1.5px solid var(--border-strong);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }
  .done .dot {
    border-color: var(--sage);
    background: var(--sage);
    color: var(--bg);
  }
  .now .dot {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--accent-fg);
  }
  .what {
    display: flex;
    flex-direction: column;
    font-size: var(--text-sm);
  }
  .what b {
    font-size: var(--text-md);
    font-weight: 500;
  }
  .done .what,
  .now .what {
    color: var(--fg-dim);
  }
  .done .what b,
  .now .what b {
    color: var(--fg-strong);
  }
  .when {
    font-size: var(--text-xs);
  }
  .compare {
    margin-top: 10px;
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    background: var(--bg-sunk);
    border: 1px solid var(--border);
  }
  .btns {
    display: flex;
    gap: 8px;
    margin-top: 10px;
  }
  .btns .danger {
    margin-left: auto;
  }
  .mismatch {
    margin: 10px 0 0;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--danger-soft);
  }
  .keep {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 14px 0 4px;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--rain-soft);
    font-size: var(--text-sm);
  }
  .revoke {
    color: var(--fg-dim);
    padding: 0 4px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th {
    padding: 0 0 8px;
    text-align: left;
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--fg-muted);
    border-bottom: 1px solid var(--border);
  }
  td {
    padding: 10px 0;
    border-bottom: 1px solid var(--border);
    vertical-align: middle;
  }
  td:first-child {
    display: flex;
    flex-direction: column;
  }
  td b.none {
    color: var(--fg-muted);
    font-weight: 500;
  }
  .made {
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .act {
    text-align: right;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 24px;
    padding: 0 10px;
    border-radius: var(--radius);
    border: 1px solid;
    font-size: var(--text-sm);
  }
  .chip.unused {
    color: var(--rain);
    border-color: color-mix(in srgb, var(--rain) 50%, transparent);
  }
  .chip.used {
    color: var(--sage);
    border-color: color-mix(in srgb, var(--sage) 50%, transparent);
  }
  .empty {
    color: var(--fg-muted);
  }
</style>
