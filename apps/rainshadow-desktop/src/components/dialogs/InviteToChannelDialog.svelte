<!--
  Add to channel (GUI.md §4.8; REDESIGN §6, trust P8): pick a network member who isn't in the
  channel (a radio group: ↑↓ move, compared marks C18 beside each), then see the consequences
  before acting: what they will and won't see, the seam everyone in the channel will see, and
  what the rest of the network can infer.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { bufferKey, type BufferRef, type MemberDto } from "../../lib/api";
  import * as copy from "../../lib/copy/trust";
  import { comparedOf, splitTag } from "../../lib/flows";
  import { nickColorVar } from "../../lib/format";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import Icon from "../Icon.svelte";

  let { channel, nick: initialNick = null }: { channel: BufferRef & { kind: "channel" }; nick?: string | null } = $props();
  const app = useApp();
  /** Display name (`#name~tag` if closed): a channel is its group, not its name. */
  const view = $derived(app.view(bufferKey(channel)));
  const title = $derived(view?.dto.title ?? "channel");
  const parts = $derived(splitTag(title));
  const closed = $derived(!!view?.dto.closed);
  const net = $derived(app.net(channel.network));

  let candidates = $state<MemberDto[] | null>(null);
  let members = $state<MemberDto[]>([]);
  let picked = $state<string | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);

  onMount(async () => {
    try {
      const [all, inChan] = await Promise.all([app.backend.names({ kind: "network", network: channel.network }), app.backend.names(channel)]);
      members = inChan;
      const have = new Set(inChan.map((m) => m.id));
      candidates = all.filter((m) => !have.has(m.id) && !m.is_me).sort((a, b) => a.nick.localeCompare(b.nick));
      picked = candidates.find((m) => m.nick === initialNick)?.id ?? candidates[0]?.id ?? null;
    } catch (e) {
      error = errText(e);
      candidates = [];
    }
  });

  const who = $derived(candidates?.find((m) => m.id === picked) ?? null);
  const preview = $derived(
    who
      ? copy.addPreview({
          nick: who.nick,
          me: net?.my_nick ?? "you",
          channel: parts.name,
          network: net?.name ?? "the network",
          members: members.filter((m) => !m.is_me).map((m) => m.nick).concat(net?.my_nick ?? "you"),
          closed,
        })
      : null,
  );

  function onkeydown(e: KeyboardEvent) {
    if (!candidates?.length || !["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    e.preventDefault();
    const i = candidates.findIndex((m) => m.id === picked);
    const j =
      e.key === "Home" ? 0 : e.key === "End" ? candidates.length - 1 : (i + (e.key === "ArrowDown" ? 1 : -1) + candidates.length) % candidates.length;
    picked = candidates[j]!.id;
    (e.currentTarget as HTMLElement).querySelector<HTMLElement>(`[data-id="${picked}"]`)?.focus();
  }

  async function add() {
    if (!who) return;
    busy = true;
    try {
      await app.backend.invite(channel, who.nick);
      app.toast(`added ${who.nick} to ${title}`);
      app.close();
    } catch (e) {
      error = errText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#snippet note()}Removing someone later is for {closed ? "network ops" : "the channel's creator and network ops"}.{/snippet}

<Dialog
  title="Add to {parts.name}"
  titleTag={parts.tag}
  subtitle="{closed ? 'closed' : view?.dto.invite_only ? 'invite-only' : 'open'} · {members.length} can read"
  onclose={() => app.close()}
  testid="invite-channel-dialog"
  width={760}
  {note}
>
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
  {#if candidates === null}
    <p class="muted">…</p>
  {:else if candidates.length === 0}
    <p class="muted">Everyone on {net?.name} is already in {parts.name}.</p>
  {:else}
    <p class="label" id="add-who">People on {net?.name} who aren't in {parts.name}</p>
    <!-- svelte-ignore a11y_interactive_supports_focus -->
    <div class="people" role="radiogroup" aria-labelledby="add-who" {onkeydown}>
      {#each candidates as m (m.id)}
        {@const c = comparedOf(m)}
        <button
          role="radio"
          aria-checked={picked === m.id}
          tabindex={picked === m.id ? 0 : -1}
          class:on={picked === m.id}
          data-id={m.id}
          data-autofocus={picked === m.id ? "" : undefined}
          onclick={() => (picked = m.id)}
          data-testid="pick-{m.nick}"
        >
          <span class="radio" aria-hidden="true"></span>
          <span class="nick" style:color={nickColorVar(m.nick)}>{m.nick}</span>
          <span class="mark {c.state}">
            {#if c.state === "yes"}fingerprint compared <Icon name="check" size={13} />{:else if c.state === "changed"}key changed since you compared{:else}not compared{/if}
          </span>
        </button>
      {/each}
    </div>
    {#if who && preview}
      <section class="preview" aria-live="polite" data-testid="add-preview">
        <h3>If you add {who.nick}</h3>
        <div class="cols">
          <div>
            <p class="label">{who.nick} will see</p>
            <ul>{#each preview.willSee as w (w)}<li>{w}</li>{/each}</ul>
          </div>
          <div>
            <p class="label">{who.nick} won't see</p>
            <ul>{#each preview.wontSee as w (w)}<li>{w}</li>{/each}</ul>
          </div>
        </div>
        <dl>
          <dt>Everyone in {parts.name} sees</dt>
          <dd><span class="seam mono">+ {who.nick}</span> {preview.seam}</dd>
          <dt>The rest of {net?.name}</dt>
          <dd>{preview.rest}</dd>
        </dl>
      </section>
    {/if}
  {/if}
  {#snippet actions()}
    {#if who}<code class="cmd">/invite {who.nick}</code>{/if}
    <button class="btn" onclick={() => app.close()}>Cancel</button>
    <button class="btn primary" onclick={add} disabled={!who || busy} data-testid="add-to-channel">Add {who?.nick ?? ""}</button>
  {/snippet}
</Dialog>

<style>
  .label {
    margin: 0 0 8px;
  }
  .muted {
    color: var(--fg-muted);
  }
  .people {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .people button {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 40px;
    padding: 0 14px;
    border: 1px solid transparent;
    border-radius: var(--radius-lg);
    background: none;
    text-align: left;
  }
  .people button:hover {
    background: var(--bg-hover);
  }
  .people button.on {
    border-color: var(--accent);
    background: var(--accent-soft);
  }
  .radio {
    width: 16px;
    height: 16px;
    border-radius: 50%;
    border: 1.5px solid var(--border-strong);
  }
  .on .radio {
    border-color: var(--accent);
    background: radial-gradient(circle, var(--accent) 0 4px, transparent 4.5px);
  }
  .nick {
    flex: 1;
    font-weight: 600;
  }
  .mark {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .mark.yes {
    color: var(--sage);
  }
  .mark.changed {
    color: var(--danger);
    font-weight: 600;
  }
  .preview {
    margin-top: 16px;
    padding: 16px 18px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border);
    background: var(--bg-sunk);
  }
  h3 {
    margin: 0 0 12px;
    font-size: 14px;
    font-weight: 600;
    color: var(--fg-strong);
  }
  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 20px;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--border);
  }
  ul {
    margin: 0;
    padding-left: 16px;
    color: var(--fg-dim);
  }
  li {
    margin: 2px 0;
  }
  dl {
    display: grid;
    grid-template-columns: 130px 1fr;
    gap: 10px 16px;
    margin: 12px 0 0;
  }
  dt {
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  dd {
    margin: 0;
    color: var(--fg-dim);
  }
  .seam {
    display: inline-block;
    margin-right: 6px;
    padding: 0 8px;
    border-radius: var(--radius);
    border: 1px solid color-mix(in srgb, var(--sage) 60%, transparent);
    color: var(--sage);
    font-size: var(--text-sm);
  }
  .cmd {
    align-self: center;
    color: var(--fg-muted);
  }
</style>
