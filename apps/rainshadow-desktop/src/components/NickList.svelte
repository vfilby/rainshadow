<!--
  Nicklist (GUI.md §3): ops first (@nick), then A–Z; my nick bold; click → whois popover.
  Dev mode adds a short fingerprint after each nick (SPEC §10.1).
-->
<script lang="ts">
  import { bufferKey, sameBuffer, type BufferRef, type MemberDto } from "../lib/api";
  import { nickColorVar } from "../lib/format";
  import { errText } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";

  let { buffer }: { buffer: BufferRef } = $props();
  const app = useApp();

  const members = $derived(
    [...(app.members[bufferKey(buffer)] ?? [])].sort(
      (a, b) => Number(b.op) - Number(a.op) || a.nick.toLowerCase().localeCompare(b.nick.toLowerCase()),
    ),
  );
  const net = $derived(buffer.kind === "status" ? undefined : app.net(buffer.network));
  let open = $state<string | null>(null);
  /** Member whose kick is being confirmed, from the channel or the whole network, and the
   *  optional reason. */
  let kicking = $state<string | null>(null);
  let kickScope = $state<"channel" | "network">("channel");
  let reason = $state("");
  /** I created this channel: core lets the creator kick even without op. */
  let iCreated = $state(false);

  $effect(() => {
    const b = buffer;
    iCreated = false;
    if (b.kind !== "channel") return;
    void app.backend
      .listChannels(b.network)
      .then((cs) => {
        if (buffer === b) iCreated = cs.some((c) => !!c.buffer && sameBuffer(c.buffer, b) && c.i_created);
      })
      .catch(() => {});
  });
  const title = $derived(app.view(bufferKey(buffer))?.dto.title ?? "the channel");
  const canKick = $derived(buffer.kind === "channel" && (!!net?.i_am_op || iCreated));

  async function kick(m: MemberDto) {
    if (buffer.kind === "status") return;
    const b = buffer;
    const r = reason.trim() || null;
    if (kickScope === "network") await act(() => app.backend.kickFromNetwork(b.network, m.nick, r));
    else if (b.kind === "channel") await act(() => app.backend.kick(b, m.nick, r));
    kicking = null;
    reason = "";
  }

  async function act(fn: () => Promise<unknown>) {
    try {
      await fn();
      open = null;
    } catch (e) {
      app.toast(errText(e));
    }
  }

  /** First 8 hex digits of a grouped fingerprint (`5ac6 f8a0 …` → `5ac6f8a0`). */
  function shortFp(fp: string): string {
    return fp.replace(/\s+/g, "").slice(0, 8);
  }

  async function query(m: MemberDto) {
    if (buffer.kind === "status") return;
    const network = buffer.network;
    await act(async () => app.goTo(await app.backend.openQuery(network, m.nick)));
  }
</script>

<aside class="nicklist scroll" aria-label="Members" data-testid="nicklist">
  <h3>{members.length} {members.length === 1 ? "member" : "members"}</h3>
  <ul>
    {#each members as m (m.id)}
      <li>
        <button
          class="nick"
          class:me={m.is_me}
          aria-expanded={open === m.id}
          onclick={() => {
            open = open === m.id ? null : m.id;
            kicking = null;
          }}
          data-testid="nick-{m.nick}"
        >
          <span class="op">{m.op ? "@" : ""}</span><span style:color={nickColorVar(m.nick)}>{m.nick}</span>
          {#if app.settings.dev_mode}<span class="dfp mono" title={m.fingerprint} data-testid="nick-fp">{shortFp(m.fingerprint)}</span>{/if}
        </button>
        {#if open === m.id}
          <div class="pop" role="dialog" aria-label="About {m.nick}">
            <div class="who">
              <b style:color={nickColorVar(m.nick)}>{m.nick}</b>
              {#if m.op}<span class="tag">op</span>{/if}
              {#if m.is_me}<span class="tag">you</span>{/if}
            </div>
            <div class="label">fingerprint</div>
            <div class="fp mono">{m.fingerprint}</div>
            <p class="dim small">Compare this with what {m.is_me ? "others" : m.nick} sees to rule out a swapped key.</p>
            <div class="row">
              {#if !m.is_me}
                <button class="btn" onclick={() => query(m)}>Open query</button>
              {/if}
              {#if net?.i_am_op && !m.is_me && buffer.kind !== "status"}
                {@const network = buffer.network}
                <button class="btn" onclick={() => act(() => app.backend.setOp(network, m.nick, !m.op))}>{m.op ? "Deop" : "Op"}</button>
              {/if}
              {#if canKick && !m.is_me && kicking !== m.id}
                <button class="btn danger" onclick={() => ((kicking = m.id), (kickScope = "channel"))} data-testid="kick-{m.nick}">Kick…</button>
              {/if}
              {#if net?.i_am_op && !m.is_me && kicking !== m.id}
                <button class="btn danger" onclick={() => ((kicking = m.id), (kickScope = "network"))} data-testid="network-kick-{m.nick}"
                  >Remove from {net.name}…</button
                >
              {/if}
            </div>
            {#if kicking === m.id && kickScope === "network"}
              <form
                class="confirm"
                onsubmit={(e) => {
                  e.preventDefault();
                  void kick(m);
                }}
                data-testid="network-kick-confirm"
              >
                <p class="small">
                  Remove <b>{m.nick}</b> from the whole network <b>{net?.name}</b>? They leave every channel and
                  query in it, and the network's keys rotate so they can't read or write anything new.
                </p>
                <input class="input" bind:value={reason} placeholder="reason (optional, shown to the network)" aria-label="Removal reason" maxlength="390" />
                <div class="row">
                  <button type="button" class="btn ghost" onclick={() => (kicking = null)}>Cancel</button>
                  <button type="submit" class="btn danger" data-testid="network-kick-go">Remove {m.nick}</button>
                </div>
              </form>
            {:else if kicking === m.id && buffer.kind === "channel"}
              <form
                class="confirm"
                onsubmit={(e) => {
                  e.preventDefault();
                  void kick(m);
                }}
                data-testid="kick-confirm"
              >
                <p class="small">
                  Remove <b>{m.nick}</b> from {title}? Everyone in the channel sees who removed them.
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
</aside>

<style>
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
  .nicklist {
    width: var(--panel-w);
    flex: none;
    padding: 10px 8px;
    border-left: 1px solid var(--border);
    background: var(--bg-chat);
  }
  h3 {
    margin: 2px 8px 8px;
    font-size: 11px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--fg-faint);
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    position: relative;
  }
  .nick {
    width: 100%;
    display: flex;
    height: 24px;
    align-items: center;
    padding: 0 8px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    text-align: left;
  }
  .nick:hover {
    background: var(--bg-hover);
  }
  .nick.me {
    font-weight: 700;
  }
  .dfp {
    margin-left: auto;
    padding-left: 6px;
    font-size: 10.5px;
    font-weight: 400;
    color: var(--fg-faint);
  }
  .op {
    width: 12px;
    color: var(--accent);
    font-family: var(--font-mono);
  }
  /* Inline under the nick, not floated to the left: the nicklist is a scroll container,
     so anything positioned outside it is clipped (invisible, and clicks fall through to
     the message pane). */
  .pop {
    margin: 4px 0 8px;
    padding: 12px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--shadow);
  }
  .who {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 14px;
  }
  .tag {
    font-size: 10.5px;
    padding: 0 5px;
    border-radius: 4px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .label {
    margin-top: 10px;
    font-size: 11px;
    color: var(--fg-faint);
  }
  .fp {
    font-size: 12px;
    word-break: break-all;
  }
  .small {
    font-size: 11.5px;
  }
  .row {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
</style>
