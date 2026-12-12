<!--
  Add another of my devices (SPEC §3.2; docs/multi-device.md "Linking a device"). `/device
  link` makes the link and opens this sheet, which shows it as a QR code (the iPhone app scans
  it in Join a network) next to a Copy button for a computer (`/device add <link>` there).
  It watches my device list and says when the new one is in; nothing here talks to the
  server, the core admits the device on its own.

  The code is a secret: whoever scans it becomes me on this network. It leaves the screen as
  soon as it has been used or has run out.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { copySecret, SECRET_CLEAR_SECS, type DeviceDto } from "../../lib/api";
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

  async function refresh() {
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
    void refresh();
    const t = setInterval(() => {
      void refresh();
      if (link && Date.now() - madeMs >= GOOD_FOR_MS) {
        expired = true;
        link = null;
      }
    }, 2000);
    return () => clearInterval(t);
  });

  async function again() {
    busy = true;
    error = null;
    try {
      before = new Set((await app.backend.devices(network)).map((d) => d.fingerprint));
      link = await app.backend.createDeviceLink(network);
      madeMs = Date.now();
      expired = false;
      copied = false;
      arrived = null;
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
      error = "Couldn't reach the clipboard; the link is selected, press ⌘C.";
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

<Dialog title="Add another device" onclose={() => app.close()} testid="device-link-dialog" width={680} command="/device link">
  {#if arrived}
    <div class="in" data-testid="device-arrived" role="status">
      <span class="tick" aria-hidden="true"><Icon name="check" /></span>
      <div>
        <h3>{arrived.name} is in</h3>
        <p class="small">
          It joined as you. Your channels, direct messages and the last 7 days of history are on their way to it, and then your other
          networks; keep rainshadow open here for a few minutes.
        </p>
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
    <p class="warn" data-testid="device-link-warning">
      <Icon name="link" size={14} />
      <span>Whoever scans or pastes this becomes you, on every network you're on. Keep it between your own devices: no screenshots, no screen sharing while it's up.</span>
    </p>
    <p class="keep">
      <Icon name="moon" size={14} />
      <span>Works once, until {hhmm(madeMs + GOOD_FOR_MS)}. Keep rainshadow open here until the new device is in.</span>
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
    <button class="btn primary" onclick={() => app.close()}>Done</button>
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
