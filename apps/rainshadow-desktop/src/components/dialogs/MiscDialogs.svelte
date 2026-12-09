<!--
  Small dialogs: whois, help, leave network, add server, create/join network sheets.
  Which one shows is decided by `app.dialog.kind`.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import type { MemberDto, ServerDto } from "../../lib/api";
  import { nickColorVar } from "../../lib/format";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import CreateNetworkForm from "./CreateNetworkForm.svelte";
  import JoinNetworkForm from "./JoinNetworkForm.svelte";

  const app = useApp();
  const d = $derived(app.dialog!);

  // whois
  let who = $state<MemberDto | null>(null);
  let whoErr = $state<string | null>(null);
  // help
  let help = $state<Array<[string, string]>>([]);
  // add server
  let url = $state("http://127.0.0.1:7878");
  let token = $state("");
  let added = $state<ServerDto | null>(null);
  let serverErr = $state<string | null>(null);
  // leave
  let leaving = $state(false);
  let leaveErr = $state<string | null>(null);

  onMount(async () => {
    if (d.kind === "whois" && d.network && d.nick) {
      try {
        who = await app.backend.whois(d.network, d.nick);
      } catch (e) {
        whoErr = errText(e);
      }
    }
    if (d.kind === "help") help = await app.backend.commandHelp();
  });

  async function addServer(e: SubmitEvent) {
    e.preventDefault();
    serverErr = null;
    try {
      added = await app.backend.addServer(url.trim(), token.trim());
      await app.refreshServers();
    } catch (err) {
      serverErr = errText(err);
    }
  }

  async function leave() {
    if (!d.network) return;
    leaving = true;
    leaveErr = null;
    try {
      await app.backend.leaveNetwork(d.network);
      app.close();
    } catch (e) {
      leaveErr = errText(e);
    } finally {
      leaving = false;
    }
  }

  const SHORTCUTS: Array<[string, string]> = [
    ["⌘K", "command palette: jump anywhere, / commands, # channels, @ people"],
    ["⌘1 … ⌘9", "buffer N in the sidebar"],
    ["⌘[  ⌘]", "previous / next buffer"],
    ["⌥↑  ⌥↓", "next buffer with unread"],
    ["⌘0", "status buffer"],
    ["⌘N  ⌘J", "new network / join network"],
    ["⌘I", "invite to this network"],
    ["⌘T", "new channel"],
    ["⌘F", "search"],
    ["⌘⇧L", "toggle member list"],
    ["⌘,", "settings"],
    ["↑ (empty composer)", "edit your last message"],
    ["Tab", "complete nick or #channel"],
    ["Esc", "close thread or dialog"],
  ];
</script>

{#if d.kind === "whois"}
  <Dialog title="whois {d.nick}" onclose={() => app.close()} command="/whois {d.nick}" testid="whois-dialog">
    {#if whoErr}
      <p class="error-text">{whoErr}</p>
    {:else if !who}
      <p class="dim">…</p>
    {:else}
      <p class="who"><b style:color={nickColorVar(who.nick)}>{who.nick}</b>{who.op ? " · op" : ""}{who.is_me ? " · you" : ""}</p>
      <div class="label">fingerprint</div>
      <p class="mono fp">{who.fingerprint}</p>
      <p class="dim small">Compare it with what they see for themselves (their network header shows it).</p>
    {/if}
    {#snippet actions()}
      {#if who && !who.is_me && d.network}
        {@const network = d.network}
        {@const nick = who.nick}
        <button class="btn" onclick={async () => { app.close(); app.goTo(await app.backend.openQuery(network, nick)); }}>Open query</button>
      {/if}
      <button class="btn" onclick={() => app.close()}>Close</button>
    {/snippet}
  </Dialog>
{:else if d.kind === "help"}
  <Dialog title="Commands and shortcuts" onclose={() => app.close()} testid="help-dialog" width={620}>
    <div class="cols">
      <div>
        <h3>Commands</h3>
        <ul class="cmds">
          {#each help as [n, u] (n)}
            <li><code>{u}</code></li>
          {/each}
        </ul>
      </div>
      <div>
        <h3>Keys</h3>
        <ul class="keys">
          {#each SHORTCUTS as [k, what] (k)}
            <li><kbd>{k}</kbd> <span class="dim">{what}</span></li>
          {/each}
        </ul>
      </div>
    </div>
  </Dialog>
{:else if d.kind === "leave_network"}
  {@const net = app.net(d.network)}
  <Dialog title="Leave {net?.name ?? 'network'}?" onclose={() => app.close()} command="/network leave" testid="leave-dialog">
    <p>You'll be removed from <b>{net?.name}</b> and all its channels and queries. Local history for it is deleted.</p>
    <p class="dim">To come back you need a new invite from an op.</p>
    {#if leaveErr}<p class="error-text">{leaveErr}</p>{/if}
    {#snippet actions()}
      <button class="btn" onclick={() => app.close()}>Cancel</button>
      <button class="btn danger" onclick={leave} disabled={leaving} data-testid="confirm-leave">{leaving ? "Leaving…" : "Leave network"}</button>
    {/snippet}
  </Dialog>
{:else if d.kind === "add_server"}
  <Dialog title="Add a server" onclose={() => app.close()} command="/server add <url> <token>" testid="add-server-dialog">
    {#if added}
      <p>✓ <b>{added.url}</b> added. Messages are kept there for {Math.round(added.ttl_secs / 86400)} days.</p>
    {:else}
      <form id="add-server" onsubmit={addServer}>
        <label class="field"><span>Server URL</span><input class="input mono" bind:value={url} /></label>
        <label class="field"><span>Write token</span><input class="input mono" bind:value={token} /></label>
        {#if serverErr}<p class="error-text">{serverErr}</p>{/if}
      </form>
    {/if}
    {#snippet actions()}
      {#if added}
        <button class="btn primary" onclick={() => app.close()}>Done</button>
      {:else}
        <button class="btn" onclick={() => app.close()}>Cancel</button>
        <button class="btn primary" type="submit" form="add-server">Add server</button>
      {/if}
    {/snippet}
  </Dialog>
{:else if d.kind === "create_network"}
  <Dialog title="New network" onclose={() => app.close()} command="/network create <name> <nick>" testid="create-network-dialog">
    <CreateNetworkForm
      oncreated={(id) => {
        app.close();
        app.goTo({ kind: "network", network: id });
        app.toast("network created; invite people with ⌘I");
      }}
    />
    <p class="switch dim">Got an invite link instead? <button class="link" onclick={() => app.open({ kind: "join_network" })}>Join a network</button></p>
  </Dialog>
{:else if d.kind === "join_network"}
  <Dialog title="Join a network" onclose={() => app.close()} command="/network join <link> <nick>" testid="join-network-dialog">
    <JoinNetworkForm initialLink={d.value ?? ""} initialNick={d.nick ?? ""} />
  </Dialog>
{/if}

<style>
  .who {
    font-size: 15px;
    margin: 0 0 8px;
  }
  .label {
    font-size: 11px;
    color: var(--fg-faint);
  }
  .fp {
    font-size: 13px;
    margin: 2px 0 8px;
  }
  .small {
    font-size: 11.5px;
  }
  .cols {
    display: grid;
    grid-template-columns: 1.3fr 1fr;
    gap: 20px;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--fg-faint);
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .cmds li,
  .keys li {
    padding: 2px 0;
  }
  .cmds code {
    background: transparent;
    padding: 0;
  }
  .switch {
    margin-top: 12px;
    font-size: 12px;
  }
  .link {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
  }
</style>
