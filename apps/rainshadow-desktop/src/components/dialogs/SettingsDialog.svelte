<!-- Settings (⌘,; GUI.md §4.9) with the About box. Stored by the backend (set_settings). -->
<script lang="ts">
  import { copyText, type NotificationDetail, type ThemeDto } from "../../lib/api";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import Mountains from "../Mountains.svelte";
  import EncryptionSettings from "./EncryptionSettings.svelte";

  const app = useApp();
  // svelte-ignore state_referenced_locally
  let poll = $state(String(app.settings.poll_ms));

  const THEMES: Array<[ThemeDto, string]> = [
    ["system", "System"],
    ["light", "Light"],
    ["dark", "Dark"],
  ];

  const DETAILS: Array<[NotificationDetail, string, string]> = [
    ["name_only", "Name only", "“alice in #general”: who and where, never what was said."],
    ["name_and_text", "Name and text", "Also shows the message. Convenient, but anyone who can see your screen (or a mirrored device) can read it."],
    ["hidden", "Nothing", "Just “rainshadow · new message”: not even who it's from."],
  ];

  async function reveal() {
    try {
      await app.backend.revealDataDir();
    } catch {
      app.toast("couldn't open Finder");
    }
  }

  function applyPoll() {
    const ms = Number(poll);
    if (Number.isFinite(ms)) void app.updateSettings({ poll_ms: Math.round(ms) }).then(() => (poll = String(app.settings.poll_ms)));
  }
</script>

<Dialog title="Settings" onclose={() => app.close()} testid="settings-dialog" width={520}>
  <section>
    <h3>Appearance</h3>
    <div class="seg" role="radiogroup" aria-label="Theme">
      {#each THEMES as [v, label] (v)}
        <button
          role="radio"
          aria-checked={app.settings.theme === v}
          class:on={app.settings.theme === v}
          data-testid="theme-{v}"
          onclick={() => app.updateSettings({ theme: v })}>{label}</button
        >
      {/each}
    </div>
    <div class="seg" role="radiogroup" aria-label="Message font">
      <button role="radio" aria-checked={!app.settings.monospace} class:on={!app.settings.monospace} onclick={() => app.updateSettings({ monospace: false })}>Proportional</button>
      <button role="radio" aria-checked={app.settings.monospace} class:on={app.settings.monospace} onclick={() => app.updateSettings({ monospace: true })} data-testid="font-mono">Monospace</button>
    </div>
    <label class="field size">
      <span>Message size</span>
      <div class="row">
        <input
          type="range"
          min="11"
          max="18"
          step="1"
          value={app.settings.font_size}
          aria-label="Message font size"
          onchange={(e) => app.updateSettings({ font_size: Number(e.currentTarget.value) })}
        />
        <span class="mono dim">{app.settings.font_size}px</span>
      </div>
    </label>
    <label class="field size">
      <span>Nick column</span>
      <div class="row">
        <input
          type="range"
          min="6"
          max="24"
          step="1"
          value={app.settings.nick_width}
          aria-label="Nick column width in characters"
          data-testid="nick-width"
          onchange={(e) => app.updateSettings({ nick_width: Number(e.currentTarget.value) })}
        />
        <span class="mono dim">{app.settings.nick_width} ch</span>
      </div>
    </label>
    <label class="check">
      <input type="checkbox" checked={app.settings.show_msgids} onchange={(e) => app.updateSettings({ show_msgids: e.currentTarget.checked })} />
      Always show message ids
    </label>
    <label class="check">
      <input type="checkbox" checked={app.settings.threads_inline} onchange={(e) => app.updateSettings({ threads_inline: e.currentTarget.checked })} data-testid="set-threads-inline" />
      Also show thread replies in the channel
    </label>
  </section>

  <section>
    <h3>Notifications</h3>
    <label class="check">
      <input type="checkbox" checked={app.settings.notifications} onchange={(e) => app.updateSettings({ notifications: e.currentTarget.checked })} />
      Notify me about mentions and queries
    </label>
    <fieldset class="detail" disabled={!app.settings.notifications} data-testid="notification-detail">
      <legend>What notifications show</legend>
      {#each DETAILS as [v, label, help] (v)}
        <label class="radio">
          <input
            type="radio"
            name="notification-detail"
            value={v}
            checked={app.settings.notification_detail === v}
            onchange={() => app.updateSettings({ notification_detail: v })}
          />
          <span><b>{label}</b><small>{help}</small></span>
        </label>
      {/each}
      <small class="note">Notifications are shown by macOS outside rainshadow's encryption: they can appear on the lock screen and in Notification Center history.</small>
    </fieldset>
  </section>

  <section>
    <h3>Network</h3>
    <label class="field">
      <span>Poll interval (ms)</span>
      <div class="row">
        <input class="input mono" bind:value={poll} inputmode="numeric" style="width: 110px" aria-label="Poll interval in milliseconds" />
        <button class="btn" onclick={applyPoll}>Apply</button>
      </div>
      <small>How often mailboxes are checked (minimum 250 ms). Applies immediately.</small>
    </label>
    <label class="field">
      <span>Data directory</span>
      <div class="row">
        <code class="path">{app.dataDir}</code>
        <button class="btn ghost" onclick={() => copyText(app.backend, app.dataDir).then((ok) => ok && app.toast("path copied"))}>Copy</button>
        <button class="btn ghost" onclick={reveal} data-testid="reveal-data-dir">Show in Finder</button>
      </div>
      <small>Shared with the TUI (same identity). Only one rainshadow client can open it at a time.</small>
    </label>
  </section>

  <EncryptionSettings />

  <section>
    <h3>Developer</h3>
    <label class="check">
      <input type="checkbox" checked={app.settings.dev_mode} onchange={(e) => app.updateSettings({ dev_mode: e.currentTarget.checked })} data-testid="set-dev-mode" />
      Developer mode
    </label>
    <small class="note">A Dev button in the title bar shows the network's IDs, generation, epochs and mailboxes, and the member list shows fingerprints. Display only; never secrets. Same as <code>/dev on</code>.</small>
  </section>

  <section class="about" data-testid="about">
    <Mountains size={64} />
    <div>
      <div class="brand">rainshadow</div>
      <div class="dim">version {app.version} · {app.backend.kind === "mock" ? "mock backend (no server, no crypto)" : "rainshadow-core"}</div>
      <div class="dim small">MLS with X-Wing (ML-KEM-768 + X25519). The server stores sealed blobs in anonymous mailboxes; it never sees names.</div>
    </div>
  </section>
</Dialog>

<style>
  section {
    padding: 4px 0 14px;
    border-bottom: 1px solid var(--border);
    margin-bottom: 12px;
  }
  section:last-child {
    border-bottom: 0;
    margin-bottom: 0;
  }
  h3 {
    margin: 0 0 10px;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--fg-faint);
  }
  .seg {
    display: inline-flex;
    margin: 0 8px 10px 0;
    padding: 2px;
    border-radius: var(--radius);
    background: var(--bg-sunk);
    border: 1px solid var(--border);
  }
  .seg button {
    height: 26px;
    padding: 0 12px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--fg-dim);
  }
  .seg button.on {
    background: var(--bg-raised);
    color: var(--fg-strong);
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.2);
  }
  .size {
    margin-bottom: 4px;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
  }
  .detail {
    border: 0;
    margin: 10px 0 0;
    padding: 0;
  }
  .detail:disabled {
    opacity: 0.55;
  }
  .detail legend {
    padding: 0;
    margin-bottom: 4px;
    color: var(--fg-dim);
  }
  .radio {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    margin: 6px 0;
  }
  .radio span {
    display: flex;
    flex-direction: column;
  }
  .radio small,
  .note {
    color: var(--fg-faint);
  }
  .note {
    display: block;
    margin-top: 6px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .about {
    display: flex;
    gap: 14px;
    align-items: center;
  }
  .brand {
    font-size: 16px;
    letter-spacing: 0.25em;
    font-weight: 300;
  }
  .small {
    font-size: 11.5px;
    margin-top: 4px;
  }
</style>
