<!--
  Create a network (GUI.md §4.1/4.3): pick a server (or add one: URL + write token, verified
  by add_server), network name, nick. Used by the first-run screen and the dialog.
-->
<script lang="ts">
  import { errDetail, errText } from "../../lib/state/app.svelte";
  import ErrorText from "../ErrorText.svelte";
  import { useApp } from "../../lib/state/context";

  let { oncreated, submitLabel = "Create network" }: { oncreated: (id: string) => void; submitLabel?: string } = $props();
  const app = useApp();

  const ADD = "__add__";
  let server = $state(app.servers[0]?.url ?? ADD);
  let url = $state("http://127.0.0.1:7878");
  let token = $state("");
  let name = $state("");
  let nick = $state(app.networks[0]?.my_nick ?? "");
  let error = $state<string | null>(null);
  let errorDetail = $state<string | null>(null);
  let busy = $state(false);

  const adding = $derived(server === ADD || app.servers.length === 0);

  async function create(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    errorDetail = null;
    if (!name.trim()) return (error = "give the network a name");
    if (!nick.trim()) return (error = "pick a nick");
    busy = true;
    try {
      let serverUrl = server;
      if (adding) {
        const s = await app.backend.addServer(url.trim(), token.trim());
        await app.refreshServers();
        serverUrl = s.url;
      }
      const id = await app.backend.createNetwork(serverUrl, name.trim(), nick.trim());
      await app.refreshNetworks();
      oncreated(id);
    } catch (err) {
      error = errText(err);
      errorDetail = errDetail(err);
    } finally {
      busy = false;
    }
  }
</script>

<form onsubmit={create} data-testid="create-network-form">
  {#if app.servers.length > 0}
    <label class="field">
      <span>Server</span>
      <select class="input" bind:value={server} aria-label="Server">
        {#each app.servers as s (s.url)}
          <option value={s.url}>{s.url}</option>
        {/each}
        <option value={ADD}>Add a server…</option>
      </select>
    </label>
  {/if}
  {#if adding}
    <div class="explain" data-testid="server-explainer">
      <b>You need a rainshadow server.</b>
      It only relays sealed, anonymous blobs: it never sees names, nicks or messages, so you can
      run your own or use one a friend runs. To start one on this Mac:
      <pre class="mono">cargo run --release -p rainshadow-server</pre>
      It prints a <b>write token</b> on first start; paste it below with the server's URL. Everyone
      on a network uses the same server. Details: <i>README → Quick start → Server</i>.
    </div>
    <label class="field">
      <span>Server URL</span>
      <input class="input mono" bind:value={url} placeholder="https://rainshadow.example" autocomplete="off" data-testid="server-url" />
    </label>
    <label class="field">
      <span>Write token</span>
      <input class="input mono" bind:value={token} placeholder="from rainshadow-server's first start" autocomplete="off" data-testid="server-token" />
      <small>The server prints it once on first start (<code>rainshadow-server --show-token</code> prints it again).</small>
    </label>
  {/if}
  <label class="field">
    <span>Network name</span>
    <input class="input" bind:value={name} placeholder="ravenmoot" autocomplete="off" data-testid="network-name" />
    <small>Only members ever see it; the server stores no names.</small>
  </label>
  <label class="field">
    <span>Your nick</span>
    <input class="input" bind:value={nick} placeholder="huginn" autocomplete="off" data-testid="network-nick" />
  </label>
  {#if error}<ErrorText text={error} detail={errorDetail} testid="create-error" />{/if}
  <div class="submit">
    <button class="btn primary" type="submit" disabled={busy} data-testid="create-network-submit">{busy ? "Creating…" : submitLabel}</button>
  </div>
</form>

<style>
  .explain {
    margin-bottom: 12px;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--bg-sunk);
    color: var(--fg-dim);
    font-size: 12.5px;
    line-height: 1.5;
  }
  .explain b {
    color: var(--fg);
  }
  .explain pre {
    margin: 6px 0;
    font-size: 11.5px;
    white-space: pre-wrap;
  }
  .submit {
    display: flex;
    justify-content: flex-end;
    margin-top: 4px;
  }
</style>
