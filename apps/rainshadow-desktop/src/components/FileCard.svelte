<!--
  A shared file on a line (SPEC §8.8). Images (sniffed by the core, ≤ 16 MB) show inline once
  the line scrolls into view, and open full size on click; everything else is a card with
  Save (to Downloads) and, once saved, Show in Finder. Nothing is ever opened or run.
  The card states how long the server keeps it (trust P10).
-->
<script lang="ts">
  import { humanSize, type BufferRef, type FileDto } from "../lib/api";
  import { fileExpiry } from "../lib/conversation";
  import Icon from "./Icon.svelte";
  import { errKind } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";

  let { file, id, buffer, sentMs = null }: { file: FileDto; id: string; buffer: BufferRef; sentMs?: number | null } = $props();

  const app = useApp();
  const ttl = $derived.by(() => {
    const url = buffer.kind === "status" ? null : app.net(buffer.network)?.server_url;
    return app.servers.find((s) => s.url === url)?.ttl_secs ?? null;
  });
  let url = $state<string | null>(null);
  /** The preview failed: why, or "card" when it isn't an image after all. */
  let previewError = $state<string | null>(null);
  let saved = $state<string | null>(null);
  const expiry = $derived(sentMs ? fileExpiry(sentMs, ttl, file.cached || !!saved) : null);
  let saving = $state(false);
  let big = $state(false);

  function lazy(el: HTMLElement) {
    if (!file.previewable) return;
    const io = new IntersectionObserver((entries) => {
      if (!entries.some((e) => e.isIntersecting)) return;
      io.disconnect();
      app.previewUrl(buffer, id).then(
        (u) => (url = u),
        (e) => (previewError = errKind(e) === "not_image" ? "card" : "couldn't load the image"),
      );
    });
    io.observe(el);
    return () => io.disconnect();
  }

  async function save() {
    saving = true;
    try {
      saved = await app.saveFile(buffer, id);
    } catch {
      // toasted
    } finally {
      saving = false;
    }
  }

  const showImage = $derived(file.previewable && previewError !== "card");
</script>

<div class="file" data-testid="file" {@attach lazy}>
  {#if showImage}
    <button
      class="thumb"
      class:loading={!url}
      onclick={() => url && (big = true)}
      aria-label={`${file.name}, open full size`}
      data-testid="file-image"
    >
      {#if url}
        <img src={url} alt={file.name} />
      {:else if previewError}
        <span class="dim">{previewError}</span>
      {:else}
        <span class="dim">loading image…</span>
      {/if}
    </button>
  {/if}
  <div class="card" class:under={showImage}>
    {#if !showImage}<span class="icon" aria-hidden="true"><Icon name="file" size={18} /></span>{/if}
    <span class="meta">
      <span class="name" title={file.name}>{file.name}</span>
      <span class="size mono">{humanSize(file.size)}</span>
      {#if expiry && !showImage}<span class="expiry" data-testid="file-expiry">{expiry}</span>{/if}
    </span>
    <button class="link-btn" onclick={save} disabled={saving} data-testid="file-save">
      {saving ? "Saving…" : "Save"}
    </button>
    {#if saved}
      <button class="link-btn" onclick={() => app.backend.revealFile(saved!)} data-testid="file-reveal">Show in Finder</button>
    {/if}
  </div>
  <!-- Inside the root: the parent is white-space: pre-wrap, so no text between top-level nodes. -->
  {#if big && url}
  <div
    class="lightbox"
    role="dialog"
    aria-label={file.name}
    tabindex="-1"
    onclick={() => (big = false)}
    onkeydown={(e) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        big = false;
      }
    }}
    {@attach (el) => el.focus()}
  >
    <img src={url} alt={file.name} />
    <div class="caption">{file.name} · {humanSize(file.size)} · esc to close</div>
  </div>
  {/if}
</div>

<style>
  .file {
    white-space: normal;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    margin: 3px 0 2px;
    max-width: 100%;
  }
  .thumb {
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-raised);
    overflow: hidden;
    cursor: zoom-in;
  }
  .thumb.loading {
    width: 220px;
    height: 120px;
    cursor: default;
  }
  .thumb img {
    display: block;
    max-width: min(420px, 100%);
    max-height: 300px;
    object-fit: contain;
  }
  .card {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    max-width: min(100%, 460px);
    padding: 8px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--bg-raised);
    font-size: 12.5px;
  }
  .card.under {
    padding: 0;
    border: 0;
    background: transparent;
    font-size: 11.5px;
  }
  .card.under .meta {
    flex-direction: row;
    gap: 8px;
  }
  .meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
    line-height: 1.4;
  }
  .icon {
    color: var(--fg-muted);
  }
  .size {
    font-size: var(--text-xs, 11px);
    color: var(--fg-muted);
    font-variant-numeric: tabular-nums;
  }
  .expiry {
    margin-top: 2px;
    font-size: 12px;
    color: var(--fg-muted);
    white-space: normal;
  }
  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    unicode-bidi: isolate;
  }
  .dim {
    color: var(--fg-faint);
  }
  .link-btn {
    flex: none;
    min-height: 24px;
    border: 0;
    padding: 0 4px;
    background: transparent;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
  }
  .link-btn:hover {
    text-decoration: underline;
  }
  .lightbox {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    background: rgba(0, 0, 0, 0.82);
    cursor: zoom-out;
  }
  .lightbox img {
    max-width: 92vw;
    max-height: 86vh;
    object-fit: contain;
  }
  .lightbox .caption {
    color: #ddd;
    font-size: 12px;
  }
</style>
