<!--
  A PDF's pages, one at a time, in the image lightbox's style: ← → (or PgUp/PgDn, Home/End)
  turn pages, esc or a click outside the page closes. Drawn by pdf.js onto a canvas only
  (lib/pdf.ts): no links, no forms, no text layer, nothing in the document can act.
-->
<script lang="ts">
  import type { PDFDocumentProxy, RenderTask } from "pdfjs-dist/types/src/display/api";
  import { humanSize } from "../lib/api";
  import { renderPage } from "../lib/pdf";
  import Icon from "./Icon.svelte";

  let {
    doc,
    name,
    size,
    onclose,
  }: { doc: PDFDocumentProxy; name: string; size: number; onclose: () => void } = $props();

  let page = $state(1);
  const count = $derived(doc.numPages);
  let failed = $state(false);

  function go(n: number) {
    page = Math.min(count, Math.max(1, n));
  }

  function draw(canvas: HTMLCanvasElement) {
    const n = page;
    let task: RenderTask | null = null;
    let gone = false;
    failed = false;
    void renderPage(doc, n, canvas, window.innerWidth * 0.9, window.innerHeight * 0.8).then(
      (t) => {
        if (gone) return t.cancel();
        task = t;
        t.promise.catch((e: { name?: string }) => {
          if (e?.name !== "RenderingCancelledException") failed = true;
        });
      },
      () => (failed = true),
    );
    return () => {
      gone = true;
      task?.cancel();
    };
  }

  function onkeydown(e: KeyboardEvent) {
    const k = e.key;
    if (k === "Escape") onclose();
    else if (k === "ArrowRight" || k === "PageDown" || k === " ") go(page + 1);
    else if (k === "ArrowLeft" || k === "PageUp") go(page - 1);
    else if (k === "Home") go(1);
    else if (k === "End") go(count);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
</script>

<div
  class="lightbox"
  role="dialog"
  aria-modal="true"
  aria-label={`${name}, page ${page} of ${count}`}
  tabindex="-1"
  data-testid="pdf-viewer"
  onclick={(e) => e.target === e.currentTarget && onclose()}
  {onkeydown}
  {@attach (el) => el.focus()}
>
  <div class="stage">
    <button class="turn" onclick={() => go(page - 1)} disabled={page <= 1} aria-label="Previous page" data-testid="pdf-prev"
      ><Icon name="back" size={18} /></button
    >
    <canvas class="page" {@attach draw} data-testid="pdf-page" data-page={page}></canvas>
    <button class="turn" onclick={() => go(page + 1)} disabled={page >= count} aria-label="Next page" data-testid="pdf-next"
      ><Icon name="forward" size={18} /></button
    >
  </div>
  <div class="caption">
    <span class="name">{name}</span> · {humanSize(size)} ·
    <span class="count" data-testid="pdf-count">page {page} of {count}</span>{#if failed}
      · couldn't draw this page{/if} · ← → to turn · esc to close
  </div>
</div>

<style>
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
    white-space: normal;
    outline: none;
  }
  .stage {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .page {
    display: block;
    background: #fff;
    box-shadow: 0 8px 40px rgba(0, 0, 0, 0.45);
  }
  .turn {
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.08);
    color: #ddd;
    cursor: pointer;
  }
  .turn:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.16);
  }
  .turn:disabled {
    opacity: 0.25;
    cursor: default;
  }
  .caption {
    color: #ddd;
    font-size: 12px;
  }
  .caption .name {
    unicode-bidi: isolate;
  }
  .count {
    font-variant-numeric: tabular-nums;
  }
</style>
