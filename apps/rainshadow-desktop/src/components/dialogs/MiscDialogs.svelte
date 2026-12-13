<!--
  Small dialogs: whois, help, leave network, create/join network sheets.
  Which one shows is decided by `app.dialog.kind`.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import type { MemberDto } from "../../lib/api";
  import * as copy from "../../lib/copy/trust";
  import { comparedOf } from "../../lib/flows";
  import { nickColorVar } from "../../lib/format";
  import { here, keys } from "../../lib/platform";
  import { errKind, errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import GetIn from "./GetIn.svelte";

  const app = useApp();
  const d = $derived(app.dialog!);

  // whois
  let who = $state<MemberDto | null>(null);
  let whoErr = $state<string | null>(null);
  // help
  let help = $state<Array<[string, string]>>([]);
  // leave
  let leaving = $state(false);
  let leaveErr = $state<string | null>(null);
  /** SPEC §3.3: recovery gating is on and my other devices are on the network, so leaving
   *  takes the recovery key (which removes them by commit). */
  let leaveKey = $state("");
  let leaveNeedsKey = $state(false);
  // device remove (where gating is on)
  let removing = $state(false);
  let removeErr = $state<string | null>(null);
  let removeKey = $state("");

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

  async function markCompared(on: boolean) {
    if (!who || !d.network) return;
    try {
      await app.shell.setCompared(d.network, who, on);
      who = await app.backend.whois(d.network, who.nick);
    } catch (e) {
      whoErr = errText(e);
    }
  }

  async function leave() {
    if (!d.network) return;
    leaving = true;
    leaveErr = null;
    try {
      const key = leaveKey.trim() || d.value?.trim() || null;
      await app.backend.leaveNetwork(d.network, key);
      app.close();
    } catch (e) {
      if (errKind(e) === "recovery_key_required") leaveNeedsKey = true;
      leaveErr = errText(e);
    } finally {
      leaving = false;
      leaveKey = "";
    }
  }

  async function removeDevice(e: SubmitEvent) {
    e.preventDefault();
    if (!d.network || !d.value || !removeKey.trim()) return;
    removing = true;
    removeErr = null;
    try {
      await app.backend.removeDevice(d.network, d.value, removeKey.trim());
      app.info("device removed; members' apps take it out of your channels within seconds");
      app.close();
    } catch (err) {
      removeErr = errText(err);
    } finally {
      removing = false;
      removeKey = "";
    }
  }

  const SHORTCUTS: Array<[string, string]> = [
    [keys("⌘K"), "command palette: jump anywhere, / commands, # channels, @ people"],
    [`${keys("⌘1")} … ${keys("⌘9")}`, "buffer N in the sidebar"],
    [`${keys("⌘[")}  ${keys("⌘]")}`, "previous / next buffer"],
    [`${keys("⌥↑")}  ${keys("⌥↓")}`, "next buffer with unread"],
    [keys("⌘0"), "status buffer"],
    [`${keys("⌘N")}  ${keys("⌘J")}`, "new network / join network"],
    [keys("⌘I"), "invite to this network"],
    [keys("⌘T"), "new channel"],
    [keys("⌘F"), "search"],
    [keys("⌘⇧L"), "toggle member list"],
    [keys("⌘,"), "settings"],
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
      {#if !who.is_me}
        {@const c = comparedOf(who)}
        <p class="mark {c.state}" data-testid="whois-compared">
          {c.state === "yes" ? `compared, on ${here()}` : c.state === "changed" ? copy.compared.changed(who.nick) : "not compared"}
        </p>
        <p class="dim small">{copy.compared.how(who.nick)} {copy.compared.explain}</p>
      {/if}
    {/if}
    {#snippet actions()}
      {#if who && !who.is_me && d.network}
        {@const network = d.network}
        {@const nick = who.nick}
        {#if comparedOf(who).state === "yes"}
          <button class="btn ghost" onclick={() => markCompared(false)}>Forget the mark</button>
        {:else}
          <button class="btn" onclick={() => markCompared(true)} data-testid="whois-mark-compared">We compared, it matches</button>
        {/if}
        <button class="btn" onclick={async () => { app.close(); app.goTo(await app.backend.openQuery(network, nick)); }}>Message</button>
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
    {#if leaveNeedsKey}
      <label class="field">
        <span>Recovery key <small class="dim">(your other devices are on this network; removing them takes it)</small></span>
        <input class="input mono" type="password" autocomplete="off" spellcheck="false" bind:value={leaveKey} placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX" data-testid="leave-recovery-key" />
      </label>
    {/if}
    {#if leaveErr}<p class="error-text">{leaveErr}</p>{/if}
    {#snippet actions()}
      <button class="btn" onclick={() => app.close()}>Cancel</button>
      <button class="btn danger" onclick={leave} disabled={leaving || (leaveNeedsKey && !leaveKey.trim())} data-testid="confirm-leave">{leaving ? "Leaving…" : "Leave network"}</button>
    {/snippet}
  </Dialog>
{:else if d.kind === "device_remove"}
  {@const net = app.net(d.network)}
  <Dialog title="Remove a device" onclose={() => app.close()} command="/device remove {d.value}" testid="device-remove-dialog">
    <form onsubmit={removeDevice} data-testid="device-remove-form">
      <p>
        Taking <b>{d.value}</b> off <b>{net?.name ?? "this network"}</b> (and every other network it's on) needs your recovery key: you turned on
        asking for it, so a stolen device can't remove the others.
      </p>
      <label class="field">
        <span>Recovery key</span>
        <input class="input mono" type="password" autocomplete="off" spellcheck="false" bind:value={removeKey} placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX" data-autofocus data-testid="remove-recovery-key" />
      </label>
      {#if removeErr}<p class="error-text">{removeErr}</p>{/if}
    </form>
    {#snippet actions()}
      <button class="btn" onclick={() => app.close()}>Cancel</button>
      <button class="btn danger" onclick={(e) => removeDevice(e as unknown as SubmitEvent)} disabled={removing || !removeKey.trim()} data-testid="confirm-remove-device">{removing ? "Removing…" : "Remove device"}</button>
    {/snippet}
  </Dialog>
{:else if d.kind === "quit"}
  {@const owed = app.historyOwed}
  {@const names = [...new Set(owed.map((t) => t.device))].join(", ")}
  <Dialog title="Quit rainshadow?" onclose={() => app.close()} testid="quit-dialog">
    <p>
      History for <b>{names || "your new device"}</b> is still on its way from {here()}{owed.length > 1 ? ` (${owed.length} networks)` : ""}.
    </p>
    <p class="dim">If you quit now, it gets the rest the next time both devices are online. Keeping rainshadow open a little longer finishes it.</p>
    {#snippet actions()}
      <button class="btn primary" onclick={() => app.close()} data-testid="quit-keep">Keep open</button>
      <button
        class="btn"
        onclick={() => {
          app.close();
          void app.backend.quit();
        }}
        data-testid="quit-anyway">Quit anyway</button
      >
    {/snippet}
  </Dialog>
{:else if d.kind === "create_network" || d.kind === "join_network"}
  <Dialog
    title={d.kind === "create_network" ? "New network" : "Join a network"}
    onclose={() => app.close()}
    testid={d.kind === "create_network" ? "create-network-dialog" : "join-network-dialog"}
    width={560}
  >
    <GetIn
      initialLink={d.link ?? (d.kind === "join_network" ? d.value : "") ?? ""}
      initialName={d.kind === "create_network" ? (d.value ?? "") : ""}
      initialNick={d.nick ?? ""}
      prefer={d.kind === "create_network" ? "create" : "join"}
      onclose={() => app.close()}
      oncreated={(id) => {
        app.close();
        app.goTo({ kind: "network", network: id });
        app.toast(`network created; invite people with ${keys("⌘I")}`);
      }}
    />
  </Dialog>
{/if}

<style>
  .who {
    font-size: 15px;
    margin: 0 0 8px;
  }
  .label {
    font-size: 11px;
    color: var(--fg-muted);
  }
  .mark {
    margin: 0 0 4px;
    color: var(--fg-muted);
  }
  .mark.yes {
    color: var(--sage);
  }
  .mark.changed {
    color: var(--danger);
    font-weight: 600;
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
    letter-spacing: var(--tracking-label);
    color: var(--fg-muted);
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
</style>
