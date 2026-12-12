<!--
  What the server sees (REDESIGN §6, trust P6; SPEC §13, §13.1, §9.1). Three tabs: the
  network (what other members can infer), the server (never sees / can see, your last
  message as the server holds it, the operator's promise), and This Mac (at rest,
  notification previews, backups). All copy comes from lib/copy/trust.ts.
-->
<script lang="ts">
  import { Here, here } from "../../lib/platform";
  import { sameBuffer, type DevNetworkDto, type EncryptionDto } from "../../lib/api";
  import * as copy from "../../lib/copy/trust";
  import { bucketFor, splitTag } from "../../lib/flows";
  import { hhmm, snippet } from "../../lib/format";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import Tabs from "./Tabs.svelte";

  let { network, initial = "server" }: { network: string; initial?: string } = $props();
  const app = useApp();
  const net = $derived(app.net(network));
  const name = $derived(net?.name ?? "this network");
  const server = $derived(net?.server_url.replace(/^https?:\/\//, "") ?? "the server");
  const ttl = $derived(app.servers.find((s) => s.url === net?.server_url)?.ttl_secs ?? null);
  const serverVersion = $derived(app.serverVersion(net?.server_url));
  const serverUpdate = $derived(app.serverUpdate(net?.server_url));
  const serverLine = $derived(
    `the server ${name} uses · run by whoever gave the creation link` +
      (serverVersion ? ` · rainshadow ${serverVersion}` : "") +
      (serverUpdate ? ` (${serverUpdate} is out; its operator can update it)` : ""),
  );

  // svelte-ignore state_referenced_locally
  let tab = $state(["network", "server", "mac"].includes(initial) ? initial : "server");
  let dev = $state<DevNetworkDto | null>(null);
  let enc = $state<EncryptionDto | null>(null);

  $effect(() => {
    void app.backend
      .devInfo(network)
      .then((d) => (dev = d))
      .catch(() => (dev = null));
    void app.backend
      .encryptionStatus()
      .then((s) => (enc = s))
      .catch(() => (enc = null));
  });

  /** My newest sent line on this network, from history loaded on this Mac. */
  const last = $derived.by(() => {
    let best: { line: (typeof app.order)[number]["lines"][number]; title: string } | null = null;
    for (const v of app.order) {
      const id = v.dto.id;
      if (id.kind === "status" || id.kind === "network" || id.network !== network) continue;
      for (let i = v.lines.length - 1; i >= 0; i--) {
        const l = v.lines[i]!;
        if (l.mine && l.kind !== "notice" && l.state === "sent") {
          if (!best || l.ts_ms > best.line.ts_ms) best = { line: l, title: v.dto.title };
          break;
        }
      }
    }
    return best;
  });
  const mailbox = $derived.by(() => {
    if (!last || !dev) return null;
    const g = dev.groups.find((x) => sameBuffer(x.buffer, last.line.buffer));
    const id = g?.mailbox.stored ?? "";
    return id.length > 12 ? `${id.slice(0, 4)}…${id.slice(-4)}` : id || null;
  });

  const tabs = $derived([
    { id: "network", label: name },
    { id: "server", label: "Server" },
    { id: "mac", label: Here() },
  ]);
</script>

{#snippet head()}
  <Tabs {tabs} bind:value={tab} prefix="privacy" label="What who sees" />
{/snippet}

{#snippet note()}
  {copy.COPY_BASIS} · or type <code>/privacy {tab === "mac" ? "here" : tab}</code>
{/snippet}

<Dialog
  title={tab === "network" ? `What others on ${name} can tell` : tab === "mac" ? `What stays on ${here()}` : `What ${server} sees`}
  subtitle={tab === "server" ? serverLine : null}
  onclose={() => app.close()}
  testid="privacy-dialog"
  width={960}
  {head}
  {note}
>
  {#if tab === "server"}
    <div class="cols" role="tabpanel" id="privacy-panel-server" aria-labelledby="privacy-tab-server" data-testid="privacy-server">
      <div>
        <h3 class="label">it never sees</h3>
        <ul class="claims">
          {#each copy.serverNeverSees as c (c.lead)}
            <li><span class="dot no" aria-hidden="true"></span><span><b>{c.lead}</b>{c.rest}</span></li>
          {/each}
        </ul>
        <h3 class="label">it can see</h3>
        <ul class="claims">
          {#each copy.serverCanSee(name) as c (c.lead)}
            <li>
              <span class="dot partly" aria-hidden="true"></span>
              <span><b>{c.lead}</b>{c.rest}{#if c.note}{" "}<span class="muted">{c.note}</span>{/if}</span>
            </li>
          {/each}
        </ul>
      </div>
      <aside>
        <h3 class="label">your last message, as the server has it</h3>
        <div class="blob" data-testid="server-view">
          {#if last}
            <p class="said">{hhmm(last.line.ts_ms)} in {splitTag(last.title).name} · “{snippet(last.line.text, 48)}”</p>
            <dl class="mono">
              <dt>mailbox</dt><dd>{mailbox ?? "an anonymous 32-byte ID"}</dd>
              <dt>size</dt><dd>{bucketFor(new TextEncoder().encode(last.line.text).length)} bucket</dd>
              <dt>at</dt><dd>{new Date(last.line.ts_ms).toLocaleTimeString("en-GB")}</dd>
              <dt>type</dt><dd>ordinary message, not a membership change</dd>
              <dt>content</dt><dd class="sealed">sealed; unreadable without the group's keys</dd>
            </dl>
            <p class="why" data-testid="server-type-note">
              The server can tell ordinary messages from membership changes (someone joining, leaving or
              being removed, or the group's keys changing), because it keeps those changes in order so every
              member agrees which came first. It can't see what changed, or who.
            </p>
          {:else}
            <p class="said">Nothing you've written on {name} is in the history loaded here yet.</p>
            <dl class="mono">
              <dt>mailbox</dt><dd>an anonymous 32-byte ID</dd>
              <dt>size</dt><dd>padded to a fixed bucket</dd>
              <dt>content</dt><dd class="sealed">sealed</dd>
            </dl>
          {/if}
        </div>
        <ul class="claims">
          {#each copy.serverKeeps(ttl) as c (c.lead)}
            <li><span class="dot yes" aria-hidden="true"></span><span><b>{c.lead}</b>{c.rest}</span></li>
          {/each}
        </ul>
        <p class="promise">{copy.operatorPromise}</p>
        <p class="muted small">{copy.forkingServer}</p>
      </aside>
    </div>
  {:else if tab === "network"}
    <div class="cols" role="tabpanel" id="privacy-panel-network" aria-labelledby="privacy-tab-network" data-testid="privacy-network">
      <div>
        <h3 class="label">they can tell</h3>
        <ul class="claims">
          {#each copy.networkInfers(name) as c (c.lead)}
            <li><span class="dot partly" aria-hidden="true"></span><span><b>{c.lead}</b>{c.rest}</span></li>
          {/each}
        </ul>
      </div>
      <aside>
        <h3 class="label">they never learn</h3>
        <ul class="claims">
          {#each copy.networkNeverLearns(name) as c (c.lead)}
            <li><span class="dot no" aria-hidden="true"></span><span><b>{c.lead}</b>{c.rest}</span></li>
          {/each}
        </ul>
        <p class="promise neutral">{copy.exMembers}</p>
      </aside>
    </div>
  {:else}
    <div class="cols" role="tabpanel" id="privacy-panel-mac" aria-labelledby="privacy-tab-mac" data-testid="privacy-mac">
      <div>
        <ul class="claims">
          {#each copy.thisMac(!!enc?.encrypted) as c, i (c.lead)}
            <li>
              <span class="dot {i === 0 && enc?.encrypted ? 'yes' : 'partly'}" aria-hidden="true"></span>
              <span><b>{c.lead}</b>{c.rest}</span>
            </li>
          {/each}
        </ul>
      </div>
      <aside>
        <h3 class="label">on {here()} now</h3>
        <dl class="facts">
          <dt>At rest</dt><dd>{enc ? (enc.encrypted ? "encrypted with a passcode" : "not encrypted") : "…"}</dd>
          <dt>Notifications show</dt>
          <dd>
            {!app.settings.notifications
              ? "nothing (off)"
              : app.settings.notification_detail === "name_and_text"
                ? "who, where and what was said"
                : app.settings.notification_detail === "name_only"
                  ? "who and where, never what"
                  : "only that something arrived"}
          </dd>
          <dt>Data folder</dt><dd class="mono path">{app.dataDir}</dd>
        </dl>
        <button class="btn" onclick={() => app.open({ kind: "settings", value: "encryption" })}>{enc?.encrypted ? "Encryption settings…" : "Set a passcode…"}</button>
      </aside>
    </div>
  {/if}
  {#snippet actions()}
    <button class="btn primary" onclick={() => app.close()}>Done</button>
  {/snippet}
</Dialog>

<style>
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1.5fr) minmax(0, 1fr);
    gap: 36px;
    padding-top: 10px;
  }
  .label {
    margin: 8px 0 10px;
  }
  .label:not(:first-child) {
    margin-top: 22px;
  }
  .claims {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 10px;
  }
  .claims li {
    display: flex;
    gap: 12px;
    color: var(--fg-dim);
  }
  .claims b {
    color: var(--fg-strong);
    font-weight: 600;
  }
  .dot {
    flex: none;
    width: 10px;
    height: 10px;
    margin-top: 5px;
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
  .muted {
    color: var(--fg-muted);
  }
  .small {
    font-size: var(--text-sm);
  }
  .blob {
    margin-bottom: 16px;
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    background: #141a2e;
    color: #c9cfe6;
  }
  .said {
    margin: 0 0 8px;
    color: #a2b0d8;
    font-size: var(--text-sm);
  }
  .blob dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 2px 10px;
    margin: 0;
    font-size: var(--text-sm);
  }
  .blob dt {
    color: #8a93b8;
  }
  .blob dd {
    margin: 0;
    color: #ece6d3;
  }
  .blob .sealed {
    color: #8a93b8;
  }
  .blob .why {
    margin: 10px 0 0;
    font-size: var(--text-xs, 11px);
    line-height: 1.5;
    color: #a2b0d8;
  }
  .promise {
    margin: 16px 0 10px;
    padding: 12px 14px;
    border-radius: var(--radius-lg);
    border: 1px solid color-mix(in srgb, var(--accent) 60%, transparent);
    background: var(--accent-soft);
    color: var(--fg);
  }
  .promise.neutral {
    border-color: var(--border-strong);
    background: var(--bg-sunk);
  }
  .facts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 6px 14px;
    margin: 0 0 14px;
  }
  .facts dt {
    color: var(--fg-muted);
  }
  .facts dd {
    margin: 0;
  }
  .path {
    overflow-wrap: anywhere;
    font-size: var(--text-xs);
  }
  @media (max-width: 900px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
</style>
