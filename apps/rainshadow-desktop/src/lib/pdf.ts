// PDF page previews (files: the card's first page and the viewer), with pdf.js bundled by Vite:
// no CDN, nothing fetched. PDFs from others are untrusted, so pdf.js gets the bytes in memory
// and nothing else: no URLs to fetch fonts, CMaps, ICC profiles or wasm decoders from, no
// scripting (the sandbox isn't even loaded), no XFA, no form or link layer (pages are drawn to
// a canvas only), embedded fonts drawn as paths rather than handed to the OS font parser.
// The legacy build: the app runs in the system WKWebView back to macOS 13, which lacks some
// of the newest JS the modern build assumes.
import type { DocumentInitParameters, PDFDocumentProxy, RenderTask } from "pdfjs-dist/types/src/display/api";

type PdfJs = typeof import("pdfjs-dist");

let lib: Promise<PdfJs> | null = null;

/** pdf.js, loaded the first time a PDF is shown (a separate chunk, not in the app's start-up). */
function pdfjs(): Promise<PdfJs> {
  lib ??= Promise.all([
    import("pdfjs-dist/legacy/build/pdf.mjs") as Promise<PdfJs>,
    import("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url"),
  ]).then(([m, worker]) => {
    // A bundled file under 'self': covered by the CSP's default-src, no blob: worker.
    m.GlobalWorkerOptions.workerSrc = worker.default;
    return m;
  });
  return lib;
}

/** The hardened options every untrusted PDF is opened with (tests check them). */
export const PDF_OPTIONS: DocumentInitParameters = {
  // Nothing from the network: no fetches in the worker, no URLs to fetch from at all
  // (cMapUrl, standardFontDataUrl, iccUrl, wasmUrl stay unset; pdf.js falls back to
  // the system fonts canvas draws with, and skips JPX/JBIG2 images it can't decode).
  useWorkerFetch: false,
  // No WebAssembly decoders (the CSP has no 'wasm-unsafe-eval' anyway).
  useWasm: false,
  disableRange: true,
  disableStream: true,
  disableAutoFetch: true,
  // XFA forms are HTML-ish and scripted: never.
  enableXfa: false,
  // Embedded fonts become canvas paths (pdf.js's own parser) instead of FontFaces the OS
  // parses; no local() lookups of system fonts by the document's names.
  disableFontFace: true,
  useSystemFonts: false,
  // Bound what a hostile file can make us allocate: 40 megapixels per image.
  maxImageSize: 40_000_000,
  // Pages draw on this thread into our canvas (no renderer worker to configure).
  disableWorkerRendering: true,
  enableHWA: false,
  verbosity: 0,
};

/** Open a PDF from bytes (copied: pdf.js transfers the buffer to its worker). */
export async function openPdf(bytes: ArrayBuffer): Promise<PDFDocumentProxy> {
  const m = await pdfjs();
  return m.getDocument({ ...PDF_OPTIONS, data: new Uint8Array(bytes.slice(0)) }).promise;
}

/** Draw page `n` (1-based) into `canvas`, as large as fits `maxW` × `maxH` CSS pixels, sharp on
 *  Retina. Annotations only as their printed appearance, on the canvas: nothing clickable. */
export async function renderPage(
  doc: PDFDocumentProxy,
  n: number,
  canvas: HTMLCanvasElement,
  maxW: number,
  maxH: number,
): Promise<RenderTask> {
  const m = await pdfjs();
  const page = await doc.getPage(n);
  const base = page.getViewport({ scale: 1 });
  const fit = Math.min(maxW / base.width, maxH / base.height);
  const dpr = globalThis.devicePixelRatio || 1;
  const viewport = page.getViewport({ scale: fit * dpr });
  canvas.width = Math.floor(viewport.width);
  canvas.height = Math.floor(viewport.height);
  canvas.style.width = `${Math.floor(viewport.width / dpr)}px`;
  canvas.style.height = `${Math.floor(viewport.height / dpr)}px`;
  return page.render({ canvas, viewport, annotationMode: m.AnnotationMode.ENABLE });
}

/** Thumbnails fetch the bytes by themselves only when that's cheap: the file is already on this
 *  Mac, or small. Anything else waits for "Show preview". */
export const PDF_AUTO_MAX = 2 * 1000 * 1000;

/** Largest PDF previewed at all (the bridge's PREVIEW_MAX); bigger ones are Open only. */
export const PDF_PREVIEW_MAX = 16 * 1024 * 1024;
