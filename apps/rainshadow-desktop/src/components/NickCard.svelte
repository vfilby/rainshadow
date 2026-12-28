<!--
  Nick card (nav P6; trust C18): who this is on this network, from what this Mac holds.
  Fingerprint, whether you compared it, when they last spoke (local history), channels you
  share; Message / Mention / Compare. No presence: the footer says why there's no "online".
  Opened from the title bar roster (`app.shell.nickCard`); Esc or a click outside closes it.
-->
<script lang="ts">
  import { here } from "../lib/platform";
  import { onMount } from "svelte";
  import { bufferKey } from "../lib/api";
  import { compared as comparedCopy } from "../lib/copy/trust";
  import { nickColorVar } from "../lib/format";
  import { errText } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import { whenText } from "../lib/state/shell";
  import { changeMyAvatar, removeMyAvatar } from "../lib/avatar";
  import Avatar from "./Avatar.svelte";

  const app = useApp();
  const shell = app.shell;
  // svelte-ignore state_referenced_locally
  const card = shell.nickCard!;
  const m = card.member;
  const net = $derived(app.net(card.network));
  const cmp = $derived(shell.comparedOf(card.network, m));
  let comparing = $state(false);
  /** Their picture now (the card's member is a snapshot; `members_changed` refreshes lists). */
  const avatar = $derived.by(() => {
    if (m.is_me) return app.myAvatar;
    for (const [k, ms] of Object.entries(app.members)) {
      if (k !== `net:${card.network}` && !k.startsWith(`chan:${card.network}:`) && !k.startsWith(`query:${card.network}:`)) continue;
      const x = ms.find((y) => y.id === m.id);
      if (x) return x.avatar;
    }
    return m.avatar;
  });
  let el: HTMLDivElement | undefined = $state();

  const pos = (() => {
    const r = card.anchor?.getBoundingClientRect();
    const w = 300;
    const left = Math.max(8, Math.min((r?.left ?? 200) - 24, window.innerWidth - w - 8));
    return { top: (r?.bottom ?? 60) + 8, left };
  })();

  /** Newest line from them in any buffer this Mac has loaded, or the core's answer. */
  const lastSpoke = $derived.by(() => {
    const core = (m as typeof m & { last_spoke_ms?: number | null }).last_spoke_ms;
    let best: { ts: number; where: string; thread: boolean } | null = core ? { ts: core, where: "", thread: false } : null;
    for (const v of app.bufs) {
      if (v.dto.id.kind === "status" || v.dto.id.network !== card.network) continue;
      for (let i = v.lines.length - 1; i >= 0; i--) {
        const l = v.lines[i]!;
        if (l.from !== m.id || l.kind === "notice") continue;
        if (!best || l.ts_ms > best.ts) best = { ts: l.ts_ms, where: v.dto.title, thread: !!l.reply_to };
        break;
      }
    }
    return best;
  });

  const shared = $derived(
    app.bufs
      .filter((v) => v.dto.id.kind === "channel" && v.dto.id.network === card.network && bufferKey(v.dto.id) !== app.currentKey)
      .filter((v) => (app.members[bufferKey(v.dto.id)] ?? []).some((x) => x.id === m.id))
      .map((v) => v.dto.title),
  );

  onMount(() => {
    // Membership of the other channels, so "also in" is complete.
    for (const v of app.bufs) {
      if (v.dto.id.kind === "channel" && v.dto.id.network === card.network && !app.members[bufferKey(v.dto.id)]) void app.refreshMembers(v.dto.id);
    }
    el?.querySelector<HTMLElement>("button")?.focus();
    const away = (e: MouseEvent) => {
      if (el && !el.contains(e.target as Node) && e.target !== card.anchor) close();
    };
    window.addEventListener("mousedown", away);
    return () => {
      window.removeEventListener("mousedown", away);
      card.anchor?.focus?.();
    };
  });

  function close() {
    shell.nickCard = null;
  }

  async function message() {
    try {
      app.goTo(await app.backend.openQuery(card.network, m.nick));
      close();
    } catch (e) {
      app.toast(errText(e));
    }
  }

  function mention() {
    app.requestComposer({ text: `${m.nick}: ` });
    close();
  }
</script>

<div class="card" role="dialog" aria-label="{m.nick} on {net?.name}" style:top="{pos.top}px" style:left="{pos.left}px" bind:this={el} data-testid="nick-card">
  <div class="who">
    <Avatar id={m.id} {avatar} size={40} />
    <div class="names">
      <b style:color={nickColorVar(m.nick)}>{m.nick}</b>
      <span class="muted">on {net?.name} · {m.is_me ? "you" : m.op ? "op" : "member"}{m.bot !== null ? " · bot" : ""}</span>
    </div>
  </div>
  <dl>
    <dt>fingerprint</dt>
    <dd class="mono">{m.fingerprint}</dd>
    {#if m.bot !== null}
      <dt>bot</dt>
      <dd data-testid="nick-card-bot">{m.bot ? `${m.bot}. ` : ""}Whoever runs it can read every channel it is in.</dd>
    {/if}
    {#if !m.is_me}
      <dt>compared</dt>
      <dd class:yes={cmp === "yes"} class:changed={cmp === "changed"} data-testid="nick-card-compared">
        {#if cmp === "yes"}yes, on {here()}{shell.comparedWhen(card.network, m) ? ` · ${whenText(shell.comparedWhen(card.network, m)!)}` : ""}{:else if cmp === "changed"}{comparedCopy.changed(m.nick)}{:else}not yet{/if}
      </dd>
    {/if}
    <dt>last spoke</dt>
    <dd data-testid="nick-card-last">
      {#if lastSpoke}{whenText(lastSpoke.ts)}{lastSpoke.where ? ` ${lastSpoke.thread ? "in a thread in" : "in"} ${lastSpoke.where}` : ""}{:else}not in what {here()} holds{/if}
    </dd>
    {#if shared.length}
      <dt>also in</dt>
      <dd>{shared.join(", ")}</dd>
    {/if}
  </dl>
  {#if comparing}
    <div class="compare">
      <p>{comparedCopy.how(m.nick)}</p>
      <p class="muted">Yours: <span class="mono">{net?.my_fingerprint}</span></p>
      <div class="row">
        <button class="btn primary" onclick={() => void shell.setCompared(card.network, m, true).then(close)} data-testid="nick-card-mark">They match</button>
        <button class="btn ghost" onclick={() => (comparing = false)}>Not now</button>
      </div>
    </div>
  {/if}
  <p class="honest">From {here()}'s history. rainshadow has no presence: nobody, the server included, knows who is online.</p>
  {#if m.is_me}
    <div class="row">
      <button class="btn" onclick={() => void changeMyAvatar(app)} data-testid="nick-card-avatar-change">Change picture…</button>
      {#if app.myAvatar}
        <button class="btn ghost" onclick={() => void removeMyAvatar(app)} data-testid="nick-card-avatar-remove">Remove picture</button>
      {/if}
    </div>
    <p class="hint muted">Your picture is shown beside your nick on every network.</p>
  {:else}
    <div class="row">
      <button class="btn primary" onclick={message}>Message</button>
      <button class="btn" onclick={mention}>Mention</button>
      {#if cmp === "yes"}
        <button class="btn" onclick={() => void shell.setCompared(card.network, m, false)}>Unmark</button>
      {:else}
        <button class="btn" onclick={() => (comparing = true)} data-testid="nick-card-compare">Compare</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .card {
    position: fixed;
    z-index: 70;
    width: 300px;
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--elev-2);
    animation: rise-in var(--dur-base) var(--ease-settle);
  }
  .who {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .names {
    display: flex;
    flex-direction: column;
    min-width: 0;
    font-size: 15px;
  }
  .hint {
    margin: 8px 0 0;
    font-size: var(--text-sm);
  }
  .who .muted {
    font-size: var(--text-sm);
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 12px;
    margin: 10px 0;
    font-size: var(--text-sm);
  }
  dt {
    color: var(--fg-muted);
  }
  dd {
    margin: 0;
    color: var(--fg);
  }
  dd.mono {
    font-size: var(--text-sm);
  }
  dd.yes {
    color: var(--sage);
  }
  dd.changed {
    color: var(--danger);
    font-weight: 600;
  }
  .honest {
    margin: 0 0 10px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
    font-size: var(--text-sm);
    color: var(--fg-muted);
  }
  .compare {
    margin-bottom: 10px;
    font-size: var(--text-sm);
  }
  .compare p {
    margin: 0 0 6px;
  }
  .row {
    display: flex;
    gap: 6px;
  }
</style>
