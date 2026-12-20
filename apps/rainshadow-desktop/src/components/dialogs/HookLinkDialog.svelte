<!--
  A webhook's link (SPEC §8.12). `/hook add <name>` makes the hook and opens this sheet;
  `/hook link <name>` opens it again on the device that made the hook. The link is a bearer
  capability: whoever holds it can post into the channel (the server can't read what they
  post), so it goes to the clipboard only on request, concealed and cleared like a device
  link, and never into the buffer.
-->
<script lang="ts">
  import { bufferKey, copySecret, SECRET_CLEAR_SECS, type BufferRef } from "../../lib/api";
  import { keys } from "../../lib/platform";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import Icon from "../Icon.svelte";

  let { channel, name, link, fresh }: { channel: BufferRef; name: string; link: string; fresh: boolean } = $props();
  const app = useApp();
  const title = $derived(app.view(bufferKey(channel))?.dto.title ?? "this channel");

  let copied = $state(false);
  let error = $state<string | null>(null);
  let field: HTMLTextAreaElement | undefined = $state();

  async function copyLink() {
    error = null;
    copied = await copySecret(app.backend, link);
    if (!copied) {
      field?.select();
      error = `Couldn't reach the clipboard; the link is selected, press ${keys("⌘C")}.`;
    }
  }
</script>

<Dialog title="Webhook ~{name}" onclose={() => app.close()} testid="hook-link-dialog" width={680} command="/hook {fresh ? 'add' : 'link'} {name}">
  <p class="lead">
    {#if fresh}
      <b>~{name}</b> can post into <b>{title}</b> now. Give this link to whatever will post: it is the only copy.
    {:else}
      The link for <b>~{name}</b>, which posts into <b>{title}</b>.
    {/if}
  </p>
  <textarea class="link" readonly bind:this={field} value={link} rows="3" spellcheck="false" aria-label="Webhook link" data-testid="hook-link"></textarea>
  <div class="row">
    <button class="btn copy" class:done={copied} onclick={copyLink} data-testid="copy-hook-link">
      {#if copied}<Icon name="check" /> Copied{:else}<Icon name="link" /> Copy link{/if}
    </button>
    {#if copied}
      <p class="small ok"><Icon name="check" size={14} /> Hidden from clipboard history; cleared in {SECRET_CLEAR_SECS / 60} minutes.</p>
    {/if}
  </div>
  {#if error}<p class="error-text">{error}</p>{/if}
  <section>
    <p class="eyebrow">from a script or a GitHub Actions step</p>
    <pre><code>rainshadow-hook send --link "$LINK" --text "backup finished"</code></pre>
  </section>
  <section>
    <p class="eyebrow">in front of a service that only POSTs plain webhooks</p>
    <pre><code>rainshadow-hook serve --link "$LINK" --listen 0.0.0.0:8787 --secret "$WEBHOOK_SECRET"</code></pre>
  </section>
  <p class="small dim">
    Whoever holds the link can post here as <b>~{name}</b>; the server can't read what they post. Keep it where you keep secrets.
    <code>/hook remove {name}</code> revokes it. Only this device can show the link again (<code>/hook link {name}</code>).
  </p>
  {#snippet actions()}
    <button class="btn primary" onclick={() => app.close()} data-autofocus>Done</button>
  {/snippet}
</Dialog>

<style>
  .lead {
    margin: 0 0 12px;
  }
  .link {
    width: 100%;
    box-sizing: border-box;
    resize: none;
    font-family: var(--font-mono);
    font-size: 12px;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: transparent;
    color: var(--fg);
    word-break: break-all;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 8px 0 14px;
  }
  .row p {
    margin: 0;
  }
  .ok {
    color: var(--fg-muted);
  }
  section + section {
    margin-top: 10px;
  }
  .eyebrow {
    margin: 0 0 4px;
    font-size: 11px;
    letter-spacing: var(--tracking-label);
    text-transform: uppercase;
    color: var(--fg-muted);
  }
  pre {
    margin: 0;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    font-size: 12px;
    overflow-x: auto;
  }
  .dim {
    margin: 14px 0 0;
    color: var(--fg-muted);
  }
</style>
