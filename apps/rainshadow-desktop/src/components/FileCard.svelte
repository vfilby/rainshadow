<!--
  A shared file on a line (SPEC §8.8). What shows inline is decided by the real bytes (sniffed
  by the core), never by the sender's claim:
  * images (≤ 16 MB) show once the line scrolls into view, full size on click;
  * PDFs (≤ 16 MB) show their first page, and open page by page on click (pdf.js, canvas only,
    no scripts or forms: lib/pdf.ts). The first page loads by itself only when that's cheap
    (on this Mac already, or ≤ 2 MB); otherwise "Show preview" asks first;
  * audio gets a small player; its bytes load only when play is pressed.
  Every card has Save (to Downloads) and Open (saves, then opens with the default app) or, for
  anything but documents, pictures, audio and video, Show in Finder instead: a file from
  someone else never runs (the same list as the TUI's `o`). The card states how long the server keeps it
  (trust P10).
-->
<script lang="ts" module>
  /** One sound at a time: a player that starts pauses the one before. */
  let playing: HTMLAudioElement | null = null;
</script>

<script lang="ts">
  import { fileManager } from "../lib/platform";
  import { tick } from "svelte";
  import type { PDFDocumentProxy } from "pdfjs-dist/types/src/display/api";
  import { humanSize, type BufferRef, type FileDto } from "../lib/api";
  import { fileExpiry } from "../lib/conversation";
  import { clock, sniffAudio } from "../lib/files";
  import { openPdf, PDF_AUTO_MAX, PDF_PREVIEW_MAX, renderPage } from "../lib/pdf";
  import Icon from "./Icon.svelte";
  import PdfViewer from "./PdfViewer.svelte";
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
  const saved = $derived(app.savedFiles[id] ?? null);
  const expiry = $derived(sentMs ? fileExpiry(sentMs, ttl, file.cached || !!saved) : null);
  let saving = $state(false);
  let opening = $state(false);
  let big = $state(false);

  // ----- PDF -----
  const pdfCandidate = $derived(file.media === "pdf" && file.size <= PDF_PREVIEW_MAX);
  /** idle (waiting: in view, or for "Show preview") → loading → ready; "card": not a PDF after all. */
  let pdfState = $state<"idle" | "loading" | "ready" | "error" | "card">("idle");
  let doc = $state.raw<PDFDocumentProxy | null>(null);
  let viewing = $state(false);
  let thumbBtn = $state<HTMLButtonElement | null>(null);
  const pdfAuto = $derived(file.cached || file.size <= PDF_AUTO_MAX);

  async function loadPdf() {
    if (pdfState === "loading" || pdfState === "ready") return;
    pdfState = "loading";
    try {
      const bytes = await app.backend.filePdf(buffer, id);
      const d = await openPdf(bytes);
      if (gone) return void d.loadingTask.destroy();
      doc = d;
      pdfState = "ready";
    } catch (e) {
      pdfState = errKind(e) === "not_pdf" ? "card" : "error";
    }
  }

  function drawThumb(canvas: HTMLCanvasElement) {
    if (!doc) return;
    let cancel: (() => void) | null = null;
    void renderPage(doc, 1, canvas, 150, 190).then((t) => {
      cancel = () => t.cancel();
      t.promise.catch(() => {});
    });
    return () => cancel?.();
  }

  function closeViewer() {
    viewing = false;
    thumbBtn?.focus();
  }

  // ----- audio -----
  let audio = $state<HTMLAudioElement | null>(null);
  let audioUrl = $state<string | null>(null);
  let audioState = $state<"idle" | "loading" | "ready" | "error" | "unplayable">("idle");
  let paused = $state(true);
  let time = $state(0);
  let duration = $state(0);

  async function toggle() {
    if (audioState === "loading") return;
    if (!audioUrl) {
      audioState = "loading";
      try {
        const bytes = await app.backend.fileMedia(buffer, id);
        if (gone) return;
        const type = sniffAudio(new Uint8Array(bytes, 0, Math.min(16, bytes.byteLength))) ?? "";
        audioUrl = URL.createObjectURL(new Blob([bytes], { type }));
        audioState = "ready";
      } catch (e) {
        audioState = errKind(e) === "not_media" ? "unplayable" : "error";
        return;
      }
      await tick(); // the <audio> mounts with the new src
    }
    if (!audio) return;
    if (audio.paused) {
      if (playing && playing !== audio) playing.pause();
      playing = audio;
      audio.play().catch(() => (audioState = "unplayable"));
    } else audio.pause();
  }

  function seek(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    if (audio && Number.isFinite(v)) audio.currentTime = v;
  }

  // Blob URLs live as long as the card: revoke when it unmounts (or the URL changes).
  let gone = false;
  $effect(() => {
    const u = audioUrl;
    return () => {
      if (u) URL.revokeObjectURL(u);
    };
  });
  $effect(() => () => {
    gone = true;
    if (playing === audio) playing = null;
    audio?.pause();
    void doc?.loadingTask.destroy();
  });

  function lazy(el: HTMLElement) {
    const image = file.previewable;
    const pdf = pdfCandidate && pdfAuto;
    if (!image && !pdf) return;
    const io = new IntersectionObserver((entries) => {
      if (!entries.some((e) => e.isIntersecting)) return;
      io.disconnect();
      if (pdf) return void loadPdf();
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
      await app.saveFile(buffer, id);
    } catch {
      // toasted
    } finally {
      saving = false;
    }
  }

  async function reveal() {
    try {
      await app.backend.revealFile(saved ?? (await app.saveFile(buffer, id)));
    } catch {
      // toasted
    }
  }

  async function open() {
    opening = true;
    try {
      await app.openFile(buffer, id);
    } catch {
      // toasted
    } finally {
      opening = false;
    }
  }

  const showImage = $derived(file.previewable && previewError !== "card");
  const showPdf = $derived(pdfCandidate && pdfState !== "card");
  const isAudio = $derived(file.media === "audio");
  const under = $derived(showImage || showPdf);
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
  {:else if showPdf}
    {#if pdfState === "ready" && doc}
      <button
        class="thumb page"
        bind:this={thumbBtn}
        onclick={() => (viewing = true)}
        aria-label={`${file.name}, ${doc.numPages} ${doc.numPages === 1 ? "page" : "pages"}, open`}
        data-testid="file-pdf"
      >
        <canvas {@attach drawThumb}></canvas>
      </button>
    {:else}
      <div class="thumb page loading" data-testid="file-pdf-pending">
        {#if pdfState === "loading" || (pdfState === "idle" && pdfAuto)}
          <span class="dim">loading preview…</span>
        {:else if pdfState === "error"}
          <span class="dim">couldn't load the preview</span>
          <button class="link-btn" onclick={loadPdf}>Try again</button>
        {:else}
          <button class="link-btn" onclick={loadPdf} data-testid="file-pdf-show">Show preview</button>
          <span class="dim small">{humanSize(file.size)} to fetch</span>
        {/if}
      </div>
    {/if}
  {/if}
  <div class="card" class:under class:audio={isAudio && !under}>
    {#if isAudio && !under}
      <button
        class="play"
        onclick={toggle}
        disabled={audioState === "unplayable"}
        aria-label={`${paused ? "Play" : "Pause"} ${file.name}`}
        data-testid="file-play"
        data-state={audioState}
      >
        <Icon name={paused ? "play" : "pause"} size={14} />
      </button>
    {:else if !under}
      <span class="icon" aria-hidden="true"><Icon name="file" size={18} /></span>
    {/if}
    <span class="meta">
      <span class="name" title={file.name}>{file.name}</span>
      {#if isAudio && !under}
        <span class="track">
          {#if audioState === "unplayable"}
            <span class="dim">can't be played here; Open it instead</span>
          {:else if audioState === "error"}
            <span class="dim">couldn't load it</span>
          {:else}
            <input
              class="scrub"
              type="range"
              min="0"
              max={duration || 1}
              step="0.01"
              value={time}
              disabled={audioState !== "ready"}
              oninput={seek}
              aria-label={`Position in ${file.name}`}
              data-testid="file-scrub"
              style:--p={`${duration ? (time / duration) * 100 : 0}%`}
            />
            <span class="size mono" data-testid="file-time"
              >{audioState === "ready" && duration ? `${clock(time)} / ${clock(duration)}` : humanSize(file.size)}</span
            >
          {/if}
        </span>
      {:else}
        <span class="size mono">{humanSize(file.size)}</span>
        {#if showPdf && doc}<span class="size" data-testid="file-pages">{doc.numPages} {doc.numPages === 1 ? "page" : "pages"}</span>{/if}
      {/if}
      {#if expiry && !under && !isAudio}<span class="expiry" data-testid="file-expiry">{expiry}</span>{/if}
    </span>
    <button class="link-btn" onclick={save} disabled={saving} data-testid="file-save">
      {saving ? "Saving…" : "Save"}
    </button>
    {#if file.openable}
      <button class="link-btn" onclick={open} disabled={opening} data-testid="file-open">{opening ? "Opening…" : "Open"}</button>
    {/if}
    {#if saved || !file.openable}
      <!-- Not a document, picture, audio or video: never opened, only saved and shown. -->
      <button class="link-btn" onclick={reveal} data-testid="file-reveal">Show in {fileManager()}</button>
    {/if}
  </div>
  {#if expiry && isAudio && !under}<span class="expiry below" data-testid="file-expiry">{expiry}</span>{/if}
  {#if audioUrl}
    <audio
      bind:this={audio}
      src={audioUrl}
      preload="auto"
      onplay={() => (paused = false)}
      onpause={() => (paused = true)}
      onended={() => {
        paused = true;
        time = 0;
      }}
      ontimeupdate={(e) => (time = e.currentTarget.currentTime)}
      onloadedmetadata={(e) => (duration = Number.isFinite(e.currentTarget.duration) ? e.currentTarget.duration : 0)}
      onerror={() => (audioState = "unplayable")}
      data-testid="file-audio"
    ></audio>
  {/if}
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
  {/if}{#if viewing && doc}<PdfViewer {doc} name={file.name} size={file.size} onclose={closeViewer} />{/if}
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
  /* A PDF's first page: paper on the card, the page's own proportions. */
  .thumb.page {
    background: #fff;
  }
  .thumb.page canvas {
    display: block;
  }
  .thumb.page.loading {
    width: 150px;
    height: 194px;
    flex-direction: column;
    gap: 4px;
    background: var(--bg-raised);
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
  .card.audio {
    width: min(100%, 400px);
    padding: 8px 12px 8px 10px;
  }
  .card.audio .meta {
    flex: 1;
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
  .play {
    flex: none;
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0 0 0 1px;
    border: 1px solid var(--border-strong);
    border-radius: 50%;
    background: var(--bg-sunk);
    color: var(--fg);
    cursor: pointer;
  }
  .play:hover:not(:disabled) {
    border-color: var(--accent);
    color: var(--accent);
  }
  .play:disabled {
    color: var(--fg-faint);
    cursor: default;
  }
  .play[data-state="loading"] {
    color: var(--fg-muted);
  }
  .track {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 18px;
  }
  .scrub {
    flex: 1;
    min-width: 80px;
    height: 14px;
    margin: 0;
    background: transparent;
    appearance: none;
    -webkit-appearance: none;
    cursor: pointer;
  }
  .scrub:disabled {
    cursor: default;
  }
  .scrub::-webkit-slider-runnable-track {
    height: 3px;
    border-radius: 2px;
    background: linear-gradient(to right, var(--accent) var(--p), var(--border-strong) var(--p));
  }
  .scrub::-webkit-slider-thumb {
    -webkit-appearance: none;
    width: 10px;
    height: 10px;
    margin-top: -3.5px;
    border-radius: 50%;
    background: var(--fg);
  }
  .scrub:disabled::-webkit-slider-thumb {
    background: var(--fg-faint);
  }
  .scrub::-moz-range-track {
    height: 3px;
    border-radius: 2px;
    background: var(--border-strong);
  }
  .size {
    font-size: var(--text-xs, 11px);
    color: var(--fg-muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .expiry.below {
    margin: 0 0 0 2px;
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
  .small {
    font-size: var(--text-xs);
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
