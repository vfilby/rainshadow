<!-- Settings → picture (SPEC §8.14): my avatar, one for every network. Same as /avatar. -->
<script lang="ts">
  import { changeMyAvatar, removeMyAvatar } from "../../lib/avatar";
  import { useApp } from "../../lib/state/context";
  import Avatar from "../Avatar.svelte";

  const app = useApp();
  let busy = $state(false);
  // The default orca's tint follows my member ID, which differs per network: show the first.
  const tintId = $derived(app.networks[0]?.my_member ?? "");

  async function run(fn: () => Promise<boolean>) {
    busy = true;
    try {
      await fn();
    } finally {
      busy = false;
    }
  }
</script>

<section data-testid="avatar-settings">
  <h3>picture</h3>
  <div class="row">
    <Avatar id={tintId} avatar={app.myAvatar} size={48} />
    <div class="what">
      <div class="buttons">
        <button class="btn" disabled={busy} onclick={() => run(() => changeMyAvatar(app))} data-testid="avatar-change">Change picture…</button>
        {#if app.myAvatar}
          <button class="btn ghost" disabled={busy} onclick={() => run(() => removeMyAvatar(app))} data-testid="avatar-remove">Remove picture</button>
        {/if}
      </div>
      <small class="note">Shown beside your nick on every network. PNG, JPEG, GIF or WebP; it's cropped to a small square. Same as <code>/avatar</code>.</small>
    </div>
  </div>
</section>

<style>
  section {
    padding: 4px 0 14px;
    border-bottom: 1px solid var(--border);
    margin-bottom: 12px;
  }
  h3 {
    margin: 0 0 10px;
    font-size: 12px;
    letter-spacing: var(--tracking-label);
    color: var(--fg-muted);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .what {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  .buttons {
    display: flex;
    gap: 8px;
  }
  .note {
    color: var(--fg-muted);
  }
</style>
