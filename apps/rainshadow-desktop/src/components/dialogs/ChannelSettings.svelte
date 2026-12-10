<!-- Details → Settings (REDESIGN §6: "today's channel settings unchanged"): rename, open vs
     invite-only, sidebar group (listed channels; their creator or a network op, i.e.
     `can_manage`). Everyone else sees the same facts read-only. Secret channels can't be
     changed yet (core refuses). -->
<script lang="ts">
  import type { BufferRef, ChannelDto } from "../../lib/api";
  import { bufferKey } from "../../lib/api";
  import { chanName } from "../../lib/format";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";

  let { channel, onsaved }: { channel: BufferRef & { kind: "channel" }; onsaved: () => void } = $props();
  const app = useApp();
  const dto = $derived(app.view(bufferKey(channel))?.dto);

  let all = $state<ChannelDto[] | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  // Form fields, filled once the directory entry is known.
  let name = $state("");
  let inviteOnly = $state(false);
  let group = $state("");
  let filled = false;

  // By buffer (its group), never by name: names change and a secret channel may share one.
  const info = $derived(all?.find((c) => c.buffer !== null && bufferKey(c.buffer) === bufferKey(channel)));
  const shown = $derived(dto?.title ?? info?.display ?? "channel");
  const canManage = $derived(!!info?.can_manage);
  const closed = $derived(info?.closed ?? dto?.closed ?? false);
  /** Group names already in use on this network, for the suggestions list. */
  const groups = $derived(
    [...new Set((all ?? []).map((c) => c.group).filter((g): g is string => !!g))].sort((a, b) =>
      a.toLowerCase().localeCompare(b.toLowerCase()),
    ),
  );

  async function load() {
    try {
      all = await app.backend.listChannels(channel.network);
    } catch (e) {
      error = errText(e);
      all = [];
    }
    if (!filled && info) {
      filled = true;
      name = info.name.replace(/^#/, "");
      inviteOnly = info.invite_only;
      group = info.group ?? "";
    }
  }
  // Re-query when the directory changes (someone else renamed or regrouped it meanwhile).
  $effect(() => {
    void app.directoryRev;
    void load();
  });

  const newName = $derived(chanName(name.trim() || (info?.name ?? "")));
  const changes = $derived({
    rename: !!info && name.trim() !== "" && newName !== info.name,
    mode: !!info && inviteOnly !== info.invite_only,
    group: !!info && group.trim() !== (info.group ?? ""),
  });
  const dirty = $derived(changes.rename || changes.mode || changes.group);
  const command = $derived(
    [
      changes.rename ? `/rename ${newName}` : null,
      changes.mode ? `/mode ${inviteOnly ? "invite" : "open"}` : null,
      changes.group ? (group.trim() ? `/group ${group.trim()}` : "/ungroup") : null,
    ]
      .filter(Boolean)
      .join("  ·  ") || "/rename #name  ·  /mode invite|open  ·  /group <name>",
  );

  async function save(e: SubmitEvent) {
    e.preventDefault();
    if (!dirty || busy) return;
    error = null;
    busy = true;
    try {
      // Rename last (a rename keeps the buffer; only its title changes).
      if (changes.group) await app.backend.setChannelGroup(channel, group.trim() || null);
      if (changes.mode) await app.backend.setChannelInviteOnly(channel, inviteOnly);
      if (changes.rename) await app.backend.renameChannel(channel, newName);
      filled = false;
      onsaved();
    } catch (err) {
      error = errText(err);
      void load();
    } finally {
      busy = false;
    }
  }
</script>

<div class="settings" data-testid="channel-settings">
  {#if all === null}
    <p class="dim">loading…</p>
  {:else if closed}
    <p class="facts"><b>Secret</b> · not listed in the directory; members add people with <code>/invite</code>.</p>
    <p class="dim note" data-testid="channel-settings-note">
      Secret channels can't be renamed, regrouped or opened yet.
    </p>
  {:else if info && !canManage}
    <dl class="facts">
      <dt>Name</dt>
      <dd>{info.name}</dd>
      <dt>Who can join</dt>
      <dd>{info.invite_only ? "Invite-only: listed, but only members can add people" : "Open: anyone on the network can join"}</dd>
      <dt>Group</dt>
      <dd>{info.group ?? "none"}</dd>
    </dl>
    <p class="dim note" data-testid="channel-settings-note">Only the channel's creator or a network op can change these.</p>
  {:else if info}
    <form id="channel-settings" onsubmit={save}>
      <label class="field">
        <span>Name</span>
        <div class="hash">
          <span aria-hidden="true">#</span>
          <input class="input" bind:value={name} autocomplete="off" spellcheck="false" data-testid="channel-settings-name" />
        </div>
      </label>
      <fieldset class="kind">
        <legend>Who can join</legend>
        <label class="toggle">
          <input type="radio" name="mode" value={false} bind:group={inviteOnly} data-testid="channel-settings-open" />
          <span><b>Open</b><br /><span class="dim">Listed in the directory; anyone on the network can join.</span></span>
        </label>
        <label class="toggle">
          <input type="radio" name="mode" value={true} bind:group={inviteOnly} data-testid="channel-settings-invite-only" />
          <span>
            <b>Invite-only</b><br />
            <span class="dim">Still listed, so people can see it exists, but <code>/join</code> is refused; members add people with <code>/invite</code>.</span>
          </span>
        </label>
      </fieldset>
      <label class="field">
        <span>Group</span>
        <input
          class="input"
          bind:value={group}
          list="channel-groups"
          maxlength="32"
          placeholder="none (e.g. Projects)"
          autocomplete="off"
          data-testid="channel-settings-group"
        />
        <small>Files it under a heading in everyone's sidebar. Leave empty for no group.</small>
        <datalist id="channel-groups">
          {#each groups as g (g)}<option value={g}></option>{/each}
        </datalist>
      </label>
      {#if error}<p class="error-text" role="alert">{error}</p>{/if}
    </form>
  {:else}
    <p class="dim">{shown} isn't in this network's directory.</p>
    {#if error}<p class="error-text" role="alert">{error}</p>{/if}
  {/if}
  <div class="row">
    <code class="cmd">{command}</code>
    {#if canManage && !closed}
      <button class="btn primary" type="submit" form="channel-settings" disabled={!dirty || busy} data-testid="channel-settings-save"
        >{busy ? "Saving…" : "Save"}</button
      >
    {/if}
  </div>
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 8px;
  }
  .cmd {
    color: var(--fg-muted);
    background: none;
    padding: 0;
  }
  .hash {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 15px;
    color: var(--fg-muted);
  }
  .hash .input {
    flex: 1;
  }
  .kind {
    border: 0;
    padding: 0;
    margin: 0 0 4px;
  }
  .kind legend {
    padding: 0;
    margin-bottom: 8px;
    font-size: 12px;
    font-weight: 600;
    color: var(--fg-dim);
  }
  .toggle {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin-bottom: 12px;
    font-size: 12.5px;
  }
  .toggle input {
    margin-top: 3px;
  }
  .facts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 6px 14px;
    margin: 4px 0 12px;
  }
  p.facts {
    display: block;
  }
  dt {
    font-size: 12px;
    font-weight: 600;
    color: var(--fg-dim);
  }
  dd {
    margin: 0;
  }
  .note {
    font-size: 12px;
  }
</style>
