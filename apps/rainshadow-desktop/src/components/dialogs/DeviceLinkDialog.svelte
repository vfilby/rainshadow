<!--
  Add another of my devices (SPEC §3.2; docs/multi-device.md "Linking a device"). `/device
  link` makes the link and opens this sheet, which shows it as a QR code (the iPhone app scans
  it in Join a network) next to a Copy button for a computer (`/device add <link>` there).
  It watches my device list and says when the new one is in; nothing here talks to the
  server, the core admits the device on its own.

  Then it watches the history going out to the new device (`history_transfer` events, one per
  network the link replicates to; SPEC §8.10): the sheet says "sending" until every upload is
  done, and closing it before then (Done, Esc, the X, the backdrop) asks first, because the
  new device waits for history that never comes if this Mac quits (issue #1).

  The code is a secret: whoever scans it becomes me on this network. It leaves the screen as
  soon as it has been used or has run out.
-->
<script lang="ts">
  import { keys } from "../../lib/platform";
  import { onMount } from "svelte";
  import { copySecret, SECRET_CLEAR_SECS, type DeviceDto, type DeviceLinkRequestDto, type HistoryTransferDto } from "../../lib/api";
  import { fpGroups } from "../../lib/flows";
  import { hhmm } from "../../lib/format";
  import { qr } from "../../lib/qr";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import Icon from "../Icon.svelte";

  /** How long a device link works (core: 30 minutes, single use). */
  const GOOD_FOR_MS = 30 * 60_000;

  let { network, initial }: { network: string; initial: string } = $props();
  const app = useApp();
  const net = $derived(app.net(network));

  // svelte-ignore state_referenced_locally
  let link = $state<string | null>(initial);
  let madeMs = $state(Date.now());
  let expired = $state(false);
  let copied = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let devices = $state<DeviceDto[]>([]);
  /** Fingerprints I had when the link was made; null until the first list arrives. */
  let before: Set<string> | null = null;
  let arrived = $state<DeviceDto | null>(null);
  let renaming = $state(false);
  let newName = $state("");
  let field: HTMLTextAreaElement | undefined = $state();
  /** Closing was asked for while history is still going out: confirm first. */
  let confirmClose = $state(false);
  /** History transfers that were already there when this link was made: not this link's. */
  let transfersBefore = $state(new Set(app.historyTransfers.map(transferKey)));

  function transferKey(t: HistoryTransferDto): string {
    return `${t.network}|${t.fingerprint}`;
  }

  const code = $derived.by(() => {
    if (!link) return null;
    try {
      return qr(link);
    } catch {
      return null;
    }
  });
  const me = $derived(devices.find((d) => d.this_device) ?? null);
  const showing = $derived(!!link && !arrived && !expired);

  // History going out to the new device (SPEC §8.10), one transfer per network.
  const transfers = $derived(app.historyTransfers.filter((t) => !transfersBefore.has(transferKey(t))));
  const sending = $derived(transfers.filter((t) => t.state === "expected" || t.state === "pending" || t.state === "uploading"));
  const failed = $derived(transfers.filter((t) => t.state === "failed"));
  const netsDone = $derived(new Set(transfers.filter((t) => t.state === "done").map((t) => t.network)).size);
  const netsTotal = $derived(app.networks.length);
  /** The new device is in but still waiting on this Mac. Right after it arrives the first
   *  transfer may not have been reported yet: that counts as owed too, so Done never flashes. */
  const owed = $derived(!!arrived && (sending.length > 0 || transfers.length === 0));

  function netName(id: string): string {
    return app.net(id)?.name ?? "a network";
  }

  function stateText(t: HistoryTransferDto): string {
    switch (t.state) {
      case "expected":
        return "waiting for it to ask";
      case "pending":
        return t.error ? `retrying (${t.error})` : "about to send";
      case "uploading":
        return "sending…";
      case "done":
        return "sent";
      case "failed":
        return `couldn't send: ${t.error ?? "unknown error"}`;
    }
  }

  /** Done, Esc, the X and the backdrop all come here (Esc from outside the sheet through
   *  `app.requestClose`, which asks the guard registered below). */
  function tryClose() {
    app.requestClose();
  }

  // Devices waiting on this network's link for their code (SPEC §3.2): nothing is let in
  // until the code the new device shows is typed here.
  let requests = $state<DeviceLinkRequestDto[]>([]);
  let typed = $state("");
  const typedDigits = $derived(typed.replace(/[\s-]/g, ""));

  async function refreshRequests() {
    try {
      requests = (await app.backend.deviceLinkRequests()).filter((r) => r.network === network);
    } catch {
      requests = [];
    }
  }

  $effect(() => {
    void app.linkRequestsRev;
    void refreshRequests();
  });

  async function confirmCode(e: SubmitEvent) {
    e.preventDefault();
    if (!/^\d{6}$/.test(typedDigits)) return;
    busy = true;
    error = null;
    try {
      await app.backend.confirmDeviceLink(typedDigits);
      typed = "";
      requests = [];
      await refresh();
    } catch (err) {
      error = errText(err);
    } finally {
      busy = false;
    }
  }

  async function refresh() {
    void refreshRequests();
    try {
      devices = await app.backend.devices(network);
    } catch {
      return;
    }
    if (!before) before = new Set(devices.map((d) => d.fingerprint));
    else if (!arrived) arrived = devices.find((d) => !d.this_device && !before!.has(d.fingerprint)) ?? null;
    if (arrived) {
      // its name can follow a moment after the device itself
      arrived = devices.find((d) => d.fingerprint === arrived!.fingerprint) ?? arrived;
      link = null;
    }
  }

  onMount(() => {
    app.closeGuard = () => {
      if (!owed) return true;
      confirmClose = true;
      return false;
    };
    void refresh();
    const t = setInterval(() => {
      void refresh();
      if (link && Date.now() - madeMs >= GOOD_FOR_MS) {
        expired = true;
        link = null;
      }
    }, 2000);
    return () => {
      clearInterval(t);
      app.closeGuard = null;
    };
  });

  async function again() {
    busy = true;
    error = null;
    try {
      before = new Set((await app.backend.devices(network)).map((d) => d.fingerprint));
      transfersBefore = new Set(app.historyTransfers.map(transferKey));
      link = await app.backend.createDeviceLink(network);
      madeMs = Date.now();
      expired = false;
      copied = false;
      arrived = null;
      confirmClose = false;
    } catch (e) {
      error = errText(e);
    } finally {
      busy = false;
    }
  }

  async function copyLink() {
    if (!link) return;
    error = null;
    copied = await copySecret(app.backend, link);
    if (!copied) {
      field?.select();
      error = `Couldn't reach the clipboard; the link is selected, press ${keys("⌘C")}.`;
    }
  }

  async function rename(e: SubmitEvent) {
    e.preventDefault();
    const name = newName.trim();
    if (!name) return;
    error = null;
    try {
      await app.backend.setDeviceName(name);
      renaming = false;
      await refresh();
    } catch (err) {
      error = errText(err);
    }
  }
</script>

<Dialog title="Add another device" onclose={tryClose} testid="device-link-dialog" width={680} command="/device link">
  {#if confirmClose}
    <div class="confirm" role="alertdialog" aria-labelledby="dl-confirm-title" data-testid="device-link-confirm">
      <h3 id="dl-confirm-title">History is still being sent</h3>
      <p class="small">
        If you close this now and quit, {arrived?.name ?? "the new device"} gets the rest the next time both devices are online. Keeping it open
        a little longer finishes it.
      </p>
      <div class="row">
        <button class="btn primary" onclick={() => (confirmClose = false)} data-testid="device-link-keep">Keep open</button>
        <button class="btn" onclick={() => app.close()} data-testid="device-link-close-anyway">Close anyway</button>
      </div>
    </div>
  {/if}
  {#if arrived}
    <div class="in" data-testid="device-arrived" role="status" aria-busy={owed}>
      <span class="tick" class:busy={owed} aria-hidden="true"><Icon name="check" /></span>
      <div class="intext">
        <h3>{arrived.name} is in</h3>
        {#if owed}
          <p class="small" data-testid="device-history-sending">
            It joined as you. Sending it your channels, direct messages and the last 7 days of history{netsTotal > 1
              ? `, network by network (${netsDone} of ${netsTotal} done)`
              : ""}… <b>Keep rainshadow open here until this says it's done.</b>
          </p>
        {:else if failed.length > 0}
          <p class="small" data-testid="device-history-failed">
            It joined as you, but history for {failed.map((t) => netName(t.network)).join(", ")} couldn't be sent: {failed[0]!.error ?? "unknown error"}.
            It can ask again there with <code>/device history</code>.
          </p>
        {:else}
          <p class="small" data-testid="device-history-done">
            It joined as you and has your channels, direct messages and the last 7 days of history{netsTotal > 1
              ? ` on ${netsDone === netsTotal ? "every network" : `${netsDone} of ${netsTotal} networks`}`
              : ""}. You can close this.
          </p>
        {/if}
        {#if transfers.length > 0 && netsTotal > 1}
          <ul class="transfers" data-testid="device-history-list">
            {#each transfers as t (transferKey(t))}
              <li class={t.state}><span>{netName(t.network)}</span><span class="st">{stateText(t)}</span></li>
            {/each}
          </ul>
        {/if}
      </div>
    </div>
  {:else if showing && link}
    <p class="lead">
      A phone or another computer joins as you{net?.my_nick ? ` (${net.my_nick})` : ""}: the same nick, your channels and direct messages, the
      last 7 days of history, and then every other network you're on.
    </p>
    <div class="pair">
      <div class="code" data-testid="device-qr">
        {#if code}
          <svg viewBox="0 0 {code.size} {code.size}" role="img" aria-label="Device link as a QR code" shape-rendering="crispEdges">
            <rect width={code.size} height={code.size} fill="#fff" />
            <path d={code.path} fill="#000" />
          </svg>
        {:else}
          <p class="small">This link is too long to draw as a code; copy it instead.</p>
        {/if}
      </div>
      <div class="how">
        <section>
          <p class="eyebrow">on a phone</p>
          <h3>Scan the code</h3>
          <p class="small">In rainshadow on the phone: Join a network, then Scan QR.</p>
        </section>
        <section>
          <p class="eyebrow">on a computer</p>
          <h3>Paste the link</h3>
          <p class="small">Run <code>/device add &lt;link&gt;</code> there.</p>
          <button class="btn copy" class:done={copied} onclick={copyLink} data-testid="copy-device-link">
            {#if copied}<Icon name="check" /> Copied{:else}<Icon name="link" /> Copy device link{/if}
          </button>
          {#if copied && app.backend.kind === "tauri"}
            <p class="small ok"><Icon name="check" size={14} /> Hidden from clipboard history; cleared in {SECRET_CLEAR_SECS / 60} minutes.</p>
          {/if}
          <textarea class="linkbox mono" class:sr-only={!error} readonly rows="3" value={link} bind:this={field} aria-label="Device link" tabindex="-1" data-testid="device-link"
          ></textarea>
        </section>
        <section>
          <p class="eyebrow">check it's this device</p>
          <div class="fp mono" data-testid="device-link-fp" aria-label="This device's fingerprint: {fpGroups(net?.my_fingerprint).join(', ')}">
            {#each fpGroups(net?.my_fingerprint) as g, i (i)}{#if i > 0}{" "}{/if}<span>{g}</span>{/each}
          </div>
          <p class="small">The new device shows this fingerprint before it joins.</p>
        </section>
      </div>
    </div>
    {#if requests.length > 0}
      <form class="confirmcode" onsubmit={confirmCode} data-testid="device-link-code-form">
        <h3>
          {requests.length === 1 ? `${requests[0]!.name} asks to join as you` : `${requests.length} devices ask to join as you`}
        </h3>
        <p class="small">
          Type the 6-digit code the new device shows. If it shows none, or a different one, stop: someone else has this link.
          {#if requests.length > 1}More than one device used this link, so it may have leaked.{/if}
        </p>
        <div class="row">
          <input
            class="input mono"
            bind:value={typed}
            inputmode="numeric"
            autocomplete="off"
            spellcheck="false"
            maxlength="9"
            placeholder="123 456"
            aria-label="Code the new device shows"
            data-testid="device-link-code"
          />
          <button class="btn primary" type="submit" disabled={busy || !/^\d{6}$/.test(typedDigits)} data-testid="device-link-confirm-code">Let it in</button>
        </div>
      </form>
    {/if}
    <p class="warn" data-testid="device-link-warning">
      <Icon name="link" size={14} />
      <span>Keep this between your own devices: no screenshots, no screen sharing while it's up. Whoever uses it still needs you to type the code their device shows.</span>
    </p>
    <p class="keep">
      <Icon name="moon" size={14} />
      <span>
        Works once, until {hhmm(madeMs + GOOD_FOR_MS)}. Keep rainshadow open here until the new device is in and its history has been sent;
        this sheet says when.
      </span>
    </p>
  {:else}
    <div class="gone" data-testid="device-link-expired">
      <h3>That link has run out</h3>
      <p class="small">Device links work once, for 30 minutes. Make a new one when the other device is ready.</p>
      <button class="btn primary" onclick={again} disabled={busy} data-testid="device-link-again">{busy ? "Making…" : "Make a new link"}</button>
    </div>
  {/if}
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}

  <div class="mine" data-testid="device-list">
    <p class="eyebrow">your devices on {net?.name ?? "this network"}</p>
    <ul>
      {#each devices as d (d.fingerprint)}
        <li data-testid="device-row">
          <b>{d.name}</b>
          {#if d.this_device}<span class="chip">this device</span>{:else if d.fingerprint === arrived?.fingerprint}<span class="chip new">new</span>{/if}
          <span class="mono fpsmall">{fpGroups(d.fingerprint).join(" ")}</span>
          {#if d.this_device && !renaming}
            <button
              class="btn ghost"
              onclick={() => {
                newName = d.name;
                renaming = true;
              }}
              data-testid="device-rename">Rename</button
            >
          {/if}
        </li>
      {/each}
    </ul>
    {#if renaming}
      <form class="rename" onsubmit={rename} data-testid="device-rename-form">
        <input class="input" bind:value={newName} maxlength="40" autocomplete="off" spellcheck="false" aria-label="Name for this device" data-testid="device-name" />
        <button class="btn" type="submit" disabled={!newName.trim()}>Save</button>
        <button class="btn ghost" type="button" onclick={() => (renaming = false)}>Cancel</button>
      </form>
    {/if}
    <p class="small">
      A device goes by a made-up name until you name it; others on the network see that made-up name and the fingerprint. A name you give
      stays between your own devices. Take one off with <code>/device remove &lt;name&gt;</code>.
    </p>
  </div>

  {#snippet actions()}
    {#if arrived}
      <button class="btn" onclick={again} disabled={busy} data-testid="device-link-another">Add another…</button>
    {/if}
    <button class="btn primary" onclick={tryClose} data-testid="device-link-done">{owed ? "Sending history…" : "Done"}</button>
  {/snippet}
</Dialog>

<style>
  .lead {
    margin: 4px 0 14px;
    color: var(--fg-dim);
  }
  .pair {
    display: grid;
    grid-template-columns: 248px 1fr;
    gap: 18px;
    align-items: start;
  }
  /* Always dark on white, whatever the theme: cameras want the contrast. */
  .code {
    padding: 8px;
    border-radius: var(--radius-lg);
    background: #fff;
    line-height: 0;
  }
  .code svg {
    display: block;
    width: 100%;
    height: auto;
  }
  .code .small {
    line-height: 1.4;
    color: #333;
  }
  .how {
    display: grid;
    gap: 14px;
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
    margin: 0 0 4px;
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
  .copy {
    margin-top: 6px;
  }
  .copy.done {
    background: var(--sage);
    border-color: var(--sage);
    color: var(--bg);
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
    margin: 2px 0 4px;
    font-size: 16px;
    line-height: 1.4;
    color: var(--fg-strong);
    user-select: text;
  }
  .warn,
  .keep {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    margin: 14px 0 0;
    padding: 10px 12px;
    border-radius: var(--radius);
    font-size: var(--text-sm);
  }
  .warn {
    background: var(--danger-soft);
  }
  .confirmcode {
    margin: 14px 0 0;
    padding: 12px;
    border-radius: var(--radius);
    background: var(--rain-soft);
  }
  .confirmcode h3 {
    margin: 0 0 4px;
  }
  .confirmcode .row {
    display: flex;
    gap: 8px;
    margin-top: 8px;
  }
  .confirmcode .input {
    width: 10ch;
    font-size: var(--text-lg, 1.1rem);
    letter-spacing: 0.1em;
  }
  .keep {
    margin-top: 8px;
    background: var(--rain-soft);
  }
  .warn :global(.icon),
  .keep :global(.icon) {
    flex: none;
    margin-top: 2px;
  }
  .in {
    display: flex;
    gap: 12px;
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border);
    background: var(--bg-sunk);
  }
  .tick {
    flex: none;
    width: 28px;
    height: 28px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    background: var(--sage);
    color: var(--bg);
  }
  /* History still going out: the tick breathes until it's done. */
  .tick.busy {
    background: var(--accent);
    animation: breathe 1.6s ease-in-out infinite;
  }
  @keyframes breathe {
    50% {
      opacity: 0.45;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .tick.busy {
      animation: none;
    }
  }
  .intext {
    min-width: 0;
  }
  .transfers {
    list-style: none;
    margin: 8px 0 0;
    padding: 0;
    font-size: var(--text-sm);
  }
  .transfers li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 2px 0;
    color: var(--fg-dim);
  }
  .transfers .st {
    color: var(--fg-muted);
    text-align: right;
  }
  .transfers li.done .st {
    color: var(--sage);
  }
  .transfers li.failed .st {
    color: var(--danger);
  }
  .confirm {
    margin: 0 0 14px;
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--accent);
    background: var(--rain-soft);
  }
  .confirm .row {
    display: flex;
    gap: 8px;
    margin-top: 10px;
  }
  .gone {
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border);
    background: var(--bg-sunk);
  }
  .gone .btn {
    margin-top: 8px;
  }
  .mine {
    margin-top: 18px;
    padding-top: 14px;
    border-top: 1px solid var(--border);
  }
  .mine ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .mine li {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 30px;
  }
  .mine b {
    font-weight: 500;
    color: var(--fg-strong);
  }
  .fpsmall {
    margin-left: auto;
    color: var(--fg-muted);
    font-size: var(--text-xs);
  }
  .chip {
    padding: 0 8px;
    border-radius: var(--radius);
    border: 1px solid var(--border-strong);
    color: var(--fg-dim);
    font-size: var(--text-xs);
  }
  .chip.new {
    color: var(--sage);
    border-color: color-mix(in srgb, var(--sage) 50%, transparent);
  }
  .rename {
    display: flex;
    gap: 8px;
    margin: 6px 0;
  }
  .rename .input {
    flex: 1;
  }
</style>
