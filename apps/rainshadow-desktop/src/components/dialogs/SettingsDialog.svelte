<!-- Settings (⌘,; GUI.md §4.9) with the About box. Stored by the backend (set_settings). -->
<script lang="ts">
  import { fileManager, here, keys, notifier } from "../../lib/platform";
  import { tick } from "svelte";
  import { copyText, type CatchUpOnLaunch, type Density, type NotificationDetail, type ThemeDto } from "../../lib/api";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import { FONT_SIZE, MESSAGE_FONTS, UI_SCALE } from "../../lib/state/settings";
  import Dialog from "../Dialog.svelte";
  import Icon from "../Icon.svelte";
  import Mountains from "../Mountains.svelte";
  import AvatarSettings from "./AvatarSettings.svelte";
  import EncryptionSettings from "./EncryptionSettings.svelte";
  import RecoverySettings from "./RecoverySettings.svelte";

  let { section = null }: { section?: string | null } = $props();
  const app = useApp();

  // "Set a passcode…" elsewhere opens Settings at the encryption section
  $effect(() => {
    if (section !== "encryption") return;
    void tick().then(() => {
      const el = document.querySelector<HTMLElement>('[data-testid="encryption-settings"]');
      el?.scrollIntoView({ block: "start" });
      el?.querySelector<HTMLElement>("button, input")?.focus();
    });
  });

  // C17: extra words that count as mentions, per network (core keeps them; never sent)
  let words = $state<Record<string, string[]>>({});
  let draft = $state<Record<string, string>>({});
  $effect(() => {
    for (const n of app.networks) {
      void app.backend
        .highlights(n.id)
        .then((w) => (words[n.id] = w))
        .catch(() => (words[n.id] = []));
    }
  });
  async function addWord(e: SubmitEvent, network: string) {
    e.preventDefault();
    const w = (draft[network] ?? "").trim();
    if (!w) return;
    try {
      words[network] = await app.backend.addHighlight(network, w);
      draft[network] = "";
      app.shell.echo(`Highlighting “${w}” on ${app.net(network)?.name}`, `/highlight add ${w}`);
    } catch (err) {
      app.toast(errText(err));
    }
  }
  async function removeWord(network: string, w: string) {
    try {
      words[network] = await app.backend.removeHighlight(network, w);
    } catch (err) {
      app.toast(errText(err));
    }
  }

  const LAYOUTS: Array<[Density, string, string]> = [
    ["letter", "Letter", "Runs under one name and time, a readable measure."],
    ["log", "Log", "One IRC line per message, time and nick in columns. Drag the line after the nicks to resize that column."],
  ];
  const LAUNCH: Array<[CatchUpOnLaunch, string, string]> = [
    ["when_for_you", "Catch-up when something is for you", "Otherwise the buffer you left open."],
    ["always", "Always Catch-up", "Every launch starts with what's new."],
    ["never", "The buffer you left open", `Catch-up stays one ${keys("⌘0")} away.`],
  ];
  // svelte-ignore state_referenced_locally
  let poll = $state(String(app.settings.poll_ms));
  // svelte-ignore state_referenced_locally
  let customFont = $state(app.settings.custom_font);
  function applyCustomFont() {
    void app.updateSettings({ custom_font: customFont }).then(() => (customFont = app.settings.custom_font));
  }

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
      app.toast(`couldn't open ${fileManager()}`);
    }
  }

  function applyPoll() {
    const ms = Number(poll);
    if (Number.isFinite(ms)) void app.updateSettings({ poll_ms: Math.round(ms) }).then(() => (poll = String(app.settings.poll_ms)));
  }
</script>

<Dialog title="Settings" onclose={() => app.close()} testid="settings-dialog" width={520}>
  {#if app.networks.length > 0}
    <AvatarSettings />
  {/if}

  <section>
    <h3>appearance</h3>
    <div class="seg" role="radiogroup" aria-label="Theme">
      {#each THEMES as [v, label] (v)}
        <button
          role="radio"
          aria-checked={app.settings.theme === v}
          class:on={app.settings.theme === v}
          data-testid="theme-{v}"
          data-autofocus={app.settings.theme === v ? "" : undefined}
          onclick={() => app.updateSettings({ theme: v })}>{label}</button
        >
      {/each}
    </div>
    <div class="seg" role="radiogroup" aria-label="Message font">
      {#each MESSAGE_FONTS as [v, label] (v)}
        <button
          role="radio"
          aria-checked={app.settings.message_font === v}
          class:on={app.settings.message_font === v}
          data-testid="font-{v}"
          onclick={() => app.updateSettings({ message_font: v })}>{label}</button
        >
      {/each}
    </div>
    {#if app.settings.message_font === "custom"}
      <label class="field">
        <span>Font name</span>
        <div class="row">
          <input
            class="input"
            bind:value={customFont}
            placeholder="a family installed here, e.g. Iosevka"
            style="width: 260px"
            aria-label="Custom font name"
            data-testid="custom-font"
            onchange={applyCustomFont}
          />
          <button class="btn" onclick={applyCustomFont}>Apply</button>
        </div>
        <small>For messages and the composer. If the name isn't installed on {here()}, the system font shows instead.</small>
      </label>
    {/if}
    <label class="field size">
      <span>Message size</span>
      <div class="row">
        <input
          type="range"
          min={FONT_SIZE.min}
          max={FONT_SIZE.max}
          step="1"
          value={app.settings.font_size}
          aria-label="Message font size"
          data-testid="font-size"
          onchange={(e) => app.updateSettings({ font_size: Number(e.currentTarget.value) })}
        />
        <span class="mono dim">{app.settings.font_size}px</span>
      </div>
    </label>
    <label class="field size">
      <span>Text size</span>
      <div class="row">
        <input
          type="range"
          min={UI_SCALE.min}
          max={UI_SCALE.max}
          step={UI_SCALE.step}
          value={app.settings.ui_scale}
          aria-label="Text size"
          data-testid="ui-scale"
          onchange={(e) => app.updateSettings({ ui_scale: Number(e.currentTarget.value) })}
        />
        <span class="mono dim">{app.settings.ui_scale}%</span>
        {#if app.settings.ui_scale !== UI_SCALE.def}
          <button class="btn ghost" onclick={() => app.zoom(0)} data-testid="ui-scale-reset">Reset</button>
        {/if}
      </div>
      <small>Everything in the window, like zooming a web page. <kbd>{keys("⌘=")}</kbd> and <kbd>{keys("⌘-")}</kbd> step it; View › Actual Size resets it.</small>
    </label>
    <label class="check">
      <input type="checkbox" checked={app.settings.show_msgids} onchange={(e) => app.updateSettings({ show_msgids: e.currentTarget.checked })} />
      Always show message ids
    </label>
    <label class="check">
      <input type="checkbox" checked={app.settings.threads_inline} onchange={(e) => app.updateSettings({ threads_inline: e.currentTarget.checked })} data-testid="set-threads-inline" />
      Also show thread replies in the channel
    </label>
    <label class="check">
      <input type="checkbox" checked={app.settings.show_bot_activity} onchange={(e) => app.updateSettings({ show_bot_activity: e.currentTarget.checked })} data-testid="set-bot-activity" />
      Show bot activity ("orcabot is thinking…")
    </label>
  </section>

  <section>
    <h3>messages</h3>
    <div class="seg" role="radiogroup" aria-label="Message layout">
      {#each LAYOUTS as [v, label] (v)}
        <button
          role="radio"
          aria-checked={(app.settings.density ?? "letter") === v}
          class:on={(app.settings.density ?? "letter") === v}
          data-testid="density-{v}"
          onclick={() => app.updateSettings({ density: v })}>{label}</button
        >
      {/each}
    </div>
    <small class="note inline">{LAYOUTS.find(([v]) => v === (app.settings.density ?? "letter"))?.[2]} <kbd>{keys("⌘⇧D")}</kbd> switches; a buffer can keep its own from its ⋯ menu.</small>
    <fieldset class="detail" data-testid="catch-up-on-launch">
      <legend>When rainshadow opens</legend>
      {#each LAUNCH as [v, label, help] (v)}
        <label class="radio">
          <input
            type="radio"
            name="catch-up-on-launch"
            value={v}
            checked={(app.settings.catch_up_on_launch ?? "when_for_you") === v}
            onchange={() => app.updateSettings({ catch_up_on_launch: v })}
          />
          <span><b>{label}</b><small>{help}</small></span>
        </label>
      {/each}
    </fieldset>
  </section>

  <section>
    <h3>notifications</h3>
    <label class="check">
      <input type="checkbox" checked={app.settings.notifications} onchange={(e) => app.updateSettings({ notifications: e.currentTarget.checked })} />
      Notify me about what's for you: direct messages, mentions, replies and followed threads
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
      <small class="note">Each buffer can be set to all, for you or quiet from its ⋯ menu (<code>/notify</code>).</small>
      <small class="note">Notifications are shown by {notifier()} outside rainshadow's encryption: they can appear on the lock screen and in the system's notification history.</small>
    </fieldset>
  </section>

  {#if app.networks.length > 0}
    <section data-testid="highlight-words">
      <h3>highlight words</h3>
      <small class="note inline">Words that count as mentions of you, on top of your nick. Kept on {here()}, per network. Same as <code>/highlight add</code>.</small>
      {#each app.networks as n (n.id)}
        <form class="hl" onsubmit={(e) => addWord(e, n.id)}>
          <span class="hlnet">{n.name}</span>
          <span class="chips">
            {#each words[n.id] ?? [] as w (w)}
              <span class="chip">{w}<button type="button" aria-label="Stop highlighting {w}" onclick={() => removeWord(n.id, w)}><Icon name="close" size={12} /></button></span>
            {/each}
            <input class="input" placeholder="add a word" bind:value={draft[n.id]} aria-label="Highlight word for {n.name}" data-testid="highlight-input-{n.name}" />
          </span>
        </form>
      {/each}
    </section>
  {/if}

  <section>
    <h3>network</h3>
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
        <button class="btn ghost" onclick={reveal} data-testid="reveal-data-dir">Show in {fileManager()}</button>
      </div>
      <small>Shared with the TUI (same identity). Only one rainshadow client can open it at a time.</small>
    </label>
  </section>

  <EncryptionSettings />

  <RecoverySettings />

  <section>
    <h3>developer</h3>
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
      <div class="dim" data-testid="about-version">version {app.version} · {app.backend.kind === "mock" ? "mock backend (no server, no crypto)" : "rainshadow-core"}</div>
      {#if app.latestRelease}
        <div class="dim small" data-testid="about-latest">newest release {app.latestRelease}{#if app.update} · <button class="linkish" onclick={() => app.openUpdate()}>download</button>{/if}</div>
      {/if}
      <div class="updates">
        <label class="check small">
          <input type="checkbox" checked={app.settings.check_updates} onchange={(e) => app.updateSettings({ check_updates: e.currentTarget.checked })} data-testid="set-check-updates" />
          Check for updates
        </label>
        <button class="linkish small" onclick={() => app.checkForUpdates()} data-testid="check-updates-now">Check now</button>
      </div>
      <small class="note">Looks for a newer release on GitHub at launch and every few hours. It's the only request rainshadow makes to anyone but your servers; GitHub sees your IP address, nothing else.</small>
      <div class="dim small">The server stores sealed blobs in anonymous mailboxes; it never sees names. <button class="linkish" onclick={() => app.networks[0] && app.open({ kind: "privacy", network: app.networks[0].id })}>What the server sees</button></div>
    </div>
  </section>
</Dialog>

<style>
  section :global(input[type="checkbox"]),
  section :global(input[type="radio"]),
  section :global(input[type="range"]) {
    accent-color: var(--accent);
  }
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
    letter-spacing: var(--tracking-label);
    color: var(--fg-muted);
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
    color: var(--fg-muted);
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
    font-weight: 600;
  }
  .hl {
    display: flex;
    align-items: baseline;
    gap: 12px;
    margin-top: 8px;
  }
  .hlnet {
    flex: none;
    width: 96px;
    color: var(--fg-dim);
  }
  .chips {
    flex: 1;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    height: 24px;
    padding: 0 2px 0 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-strong);
    background: var(--bg-sunk);
  }
  .chip button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    border: 0;
    background: none;
    color: var(--fg-muted);
  }
  .hl .input {
    width: 130px;
    height: 26px;
  }
  .note.inline {
    display: block;
    margin: 0 0 6px;
  }
  .updates {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin-top: 6px;
  }
  .linkish {
    border: 0;
    background: none;
    padding: 0;
    color: var(--link);
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .small {
    font-size: 11.5px;
    margin-top: 4px;
  }
</style>
