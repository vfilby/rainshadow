// Shared files on the webview side (SPEC §8.8). The real checks live in Rust
// (rainshadow_proto::files); these mirror them for the mock and for early feedback.

/** Media type from a file name's extension (a subset of rainshadow_proto::files::mime_for_name). */
export function mimeFor(name: string): string {
  const ext = /\.([^.]+)$/.exec(name)?.[1]?.toLowerCase() ?? "";
  const m: Record<string, string> = {
    png: "image/png",
    jpg: "image/jpeg",
    jpeg: "image/jpeg",
    gif: "image/gif",
    webp: "image/webp",
    pdf: "application/pdf",
    txt: "text/plain",
    md: "text/markdown",
    zip: "application/zip",
  };
  return m[ext] ?? "application/octet-stream";
}

/** Raster image by magic bytes (never SVG), like rainshadow_proto::files::sniff_image. */
export function sniffImage(b: Uint8Array): string | null {
  const starts = (sig: number[], at = 0) => sig.every((x, i) => b[at + i] === x);
  if (starts([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) return "image/png";
  if (starts([0xff, 0xd8, 0xff])) return "image/jpeg";
  if (starts([0x47, 0x49, 0x46, 0x38])) return "image/gif";
  if (b.length >= 12 && starts([0x52, 0x49, 0x46, 0x46]) && starts([0x57, 0x45, 0x42, 0x50], 8)) return "image/webp";
  return null;
}

/** A name for a pasted image that has none (`Pasted image 14.32.07.png`). */
export function pastedName(type: string, now: Date = new Date()): string {
  const ext = { "image/png": "png", "image/jpeg": "jpg", "image/gif": "gif", "image/webp": "webp" }[type] ?? "bin";
  const t = [now.getHours(), now.getMinutes(), now.getSeconds()].map((x) => String(x).padStart(2, "0")).join(".");
  return `Pasted image ${t}.${ext}`;
}
