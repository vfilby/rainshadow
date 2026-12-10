<!--
  Create a network (GUI.md §4.1/4.3): a creation link from the server's owner (it names the
  server and carries a single-use ticket), network name, nick. Used by the first-run screen
  and the dialog.
-->
<script lang="ts">
  import { cleanLink, creationTicket, inviteServer } from "../../lib/format";
  import { errDetail, errText } from "../../lib/state/app.svelte";
  import ErrorText from "../ErrorText.svelte";
  import { useApp } from "../../lib/state/context";

  let {
    oncreated,
    submitLabel = "Create network",
    initialLink = "",
    initialName = "",
    initialNick = "",
  }: {
    oncreated: (id: string) => void;
    submitLabel?: string;
    initialLink?: string;
    initialName?: string;
    initialNick?: string;
  } = $props();
  const app = useApp();

  // svelte-ignore state_referenced_locally
  let link = $state(initialLink);
  // svelte-ignore state_referenced_locally
  let name = $state(initialName);
  // svelte-ignore state_referenced_locally
  let nick = $state(initialNick || app.networks[0]?.my_nick || "");
  let error = $state<string | null>(null);
  let errorDetail = $state<string | null>(null);
  let busy = $state(false);

  const clean = $derived(cleanLink(link));
  const host = $derived(creationTicket(link) ? inviteServer(link) : null);

  async function create(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    errorDetail = null;
    if (!clean.startsWith("rainshadow://")) return (error = "paste the rainshadow:// creation link from the server's owner");
    if (!creationTicket(clean)) {
      return (error = /\/join\?/.test(clean)
        ? "that's an invite link: use it to join a network instead"
        : "that isn't a creation link (rainshadow://…/create?…)");
    }
    if (!name.trim()) return (error = "give the network a name");
    if (!nick.trim()) return (error = "pick a nick");
    busy = true;
    try {
      const id = await app.backend.createNetwork(clean, name.trim(), nick.trim());
      await app.refreshNetworks();
      await app.refreshServers();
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
  <div class="explain" data-testid="server-explainer">
    <b>Networks live on a rainshadow server.</b>
    It only relays sealed, anonymous blobs: it never sees names, nicks or messages. Its owner
    lets new networks in with a single-use <b>creation link</b>: ask them for one. If that's you,
    run:
    <pre class="mono">rainshadow-server --db rainshadow.db ticket --url &lt;its public URL&gt;</pre>
    Details: <i>README → Quick start → Server</i>.
  </div>
  <label class="field">
    <span>Creation link</span>
    <textarea
      class="input mono link"
      rows="2"
      bind:value={link}
      placeholder="rainshadow://…/create?…  (from the server's owner)"
      spellcheck="false"
      data-testid="creation-link"
    ></textarea>
    {#if host}
      <small>server <b>{host}</b> · the link works once</small>
    {/if}
  </label>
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
  .link {
    font-size: 11.5px;
    word-break: break-all;
  }
  .submit {
    display: flex;
    justify-content: flex-end;
    margin-top: 4px;
  }
</style>
