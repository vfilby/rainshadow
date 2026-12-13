<!--
  A recovery link for someone who lost every device (SPEC §3.3). `/recovery link <nick>` (or
  the member's card) makes the link and opens this sheet: a QR code for a phone, a Copy button
  for a computer. Only the member's own recovery key can use it, so the link isn't a secret
  the way a device link is; it still works once and expires in 7 days.
-->
<script lang="ts">
  import { copyText } from "../../lib/api";
  import { keys } from "../../lib/platform";
  import { qr } from "../../lib/qr";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";
  import Icon from "../Icon.svelte";

  let { network, nick, link }: { network: string; nick: string; link: string } = $props();
  const app = useApp();
  const net = $derived(app.net(network));

  let copied = $state(false);
  let error = $state<string | null>(null);
  let field: HTMLTextAreaElement | undefined = $state();

  const code = $derived.by(() => {
    try {
      return qr(link);
    } catch {
      return null;
    }
  });

  async function copyLink() {
    error = null;
    copied = await copyText(app.backend, link);
    if (!copied) {
      field?.select();
      error = `Couldn't reach the clipboard; the link is selected, press ${keys("⌘C")}.`;
    }
  }
</script>

<Dialog title="Recovery link for {nick}" onclose={() => app.close()} testid="recovery-link-dialog" width={680} command="/recovery link {nick}">
  <p class="lead">
    Give this to <b>{nick}</b>. On their new device they type their recovery key with it and are themselves again on
    <b>{net?.name ?? "this network"}</b>: same nick, same channels. Every device they had here is removed the moment this device admits them.
  </p>
  <div class="pair">
    <div class="code" data-testid="recovery-qr">
      {#if code}
        <svg viewBox="0 0 {code.size} {code.size}" role="img" aria-label="Recovery link as a QR code" shape-rendering="crispEdges">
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
        <p class="small">In rainshadow on the phone: Join a network, then Scan QR, then type the recovery key.</p>
      </section>
      <section>
        <p class="eyebrow">on a computer</p>
        <h3>Paste the link</h3>
        <p class="small">Run <code>/network recover &lt;link&gt; {nick} --key &lt;recovery key&gt;</code> there, or paste it into Join a network.</p>
        <button class="btn copy" class:done={copied} onclick={copyLink} data-testid="copy-recovery-link">
          {#if copied}<Icon name="check" /> Copied{:else}<Icon name="link" /> Copy recovery link{/if}
        </button>
      </section>
    </div>
  </div>
  <textarea class="hidden" readonly bind:this={field} value={link} aria-hidden="true" tabindex="-1"></textarea>
  {#if error}<p class="error-text">{error}</p>{/if}
  <p class="small dim">
    Works once, for 7 days, and only with {nick}'s recovery key: whoever else holds it learns nothing. Keep rainshadow running here until they're in;
    this device is the one that admits them.
  </p>
  {#snippet actions()}
    <button class="btn primary" onclick={() => app.close()} data-autofocus>Done</button>
  {/snippet}
</Dialog>

<style>
  .lead {
    margin: 0 0 14px;
  }
  .pair {
    display: grid;
    grid-template-columns: 220px 1fr;
    gap: 20px;
    align-items: start;
  }
  .code {
    padding: 10px;
    background: #fff;
    border-radius: var(--radius);
    border: 1px solid var(--border);
  }
  .code svg {
    display: block;
    width: 100%;
    height: auto;
  }
  .how section + section {
    margin-top: 14px;
  }
  .how h3 {
    margin: 0 0 4px;
  }
  .eyebrow {
    margin: 0;
    font-size: 11px;
    letter-spacing: var(--tracking-label);
    text-transform: uppercase;
    color: var(--fg-muted);
  }
  .copy {
    margin-top: 8px;
  }
  .dim {
    margin: 14px 0 0;
    color: var(--fg-muted);
  }
  .hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    opacity: 0;
    pointer-events: none;
  }
</style>
