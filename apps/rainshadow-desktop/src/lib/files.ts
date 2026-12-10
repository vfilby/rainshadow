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
    mp3: "audio/mpeg",
    m4a: "audio/mp4",
    aac: "audio/aac",
    ogg: "audio/ogg",
    oga: "audio/ogg",
    opus: "audio/ogg",
    wav: "audio/wav",
    flac: "audio/flac",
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

/** Playable audio by magic bytes, like rainshadow_proto::files::sniff_audio. */
export function sniffAudio(b: Uint8Array): string | null {
  const at = (s: string, i = 0) => [...s].every((c, j) => b[i + j] === c.charCodeAt(0));
  const x = (i: number) => b[i] ?? 0;
  if (at("ID3")) return "audio/mpeg";
  if (at("fLaC")) return "audio/flac";
  if (at("OggS")) return "audio/ogg";
  if (b.length >= 12 && at("RIFF") && at("WAVE", 8)) return "audio/wav";
  if (b.length >= 12 && at("ftyp", 4) && (at("M4A ", 8) || at("M4B ", 8))) return "audio/mp4";
  if (x(0) === 0xff && (x(1) & 0xf6) === 0xf0) return "audio/aac";
  if (x(0) === 0xff && (x(1) & 0xe0) === 0xe0 && (x(1) & 0x18) !== 0x08 && (x(1) & 0x06) !== 0 && (x(2) & 0xf0) !== 0xf0)
    return "audio/mpeg";
  return null;
}

/** A PDF by its header, like rainshadow_proto::files::sniff_pdf. */
export function sniffPdf(b: Uint8Array): boolean {
  return [..."%PDF-"].every((c, i) => b[i] === c.charCodeAt(0));
}

/** What the card offers by the claimed type or name (the bytes decide later); like dto.rs media_kind. */
export function mediaKind(name: string, mime: string): "audio" | "pdf" | null {
  const ext = /\.([^.]+)$/.exec(name)?.[1]?.toLowerCase() ?? "";
  if (mime === "application/pdf" || ext === "pdf") return "pdf";
  if (mime.startsWith("audio/") || ["mp3", "m4a", "aac", "ogg", "oga", "opus", "wav", "flac"].includes(ext)) return "audio";
  return null;
}

/** What Open hands to the default app: documents, pictures, audio and video. The same list
 *  as rainshadow_proto::files::OPENABLE_EXTS (the bridge enforces it; a test keeps them equal). */
export const OPENABLE_EXTS = [
  "pdf", "txt", "md", "csv", "json", "log", "rtf", "epub", "docx", "xlsx", "pptx", "odt", "ods", "odp", "png", "jpg",
  "jpeg", "gif", "webp", "heic", "bmp", "tif", "tiff", "mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "mp4",
  "mov", "m4v", "webm", "mkv",
];

export function openableName(name: string): boolean {
  const m = /^(.+)\.([^.]+)$/.exec(name.replace(/^.*\//, ""));
  return !!m && OPENABLE_EXTS.includes(m[2]!.toLowerCase());
}

/** `m:ss` for a player's clock. */
export function clock(secs: number): string {
  if (!Number.isFinite(secs) || secs < 0) secs = 0;
  const s = Math.floor(secs);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** A name for a pasted image that has none (`Pasted image 14.32.07.png`). */
export function pastedName(type: string, now: Date = new Date()): string {
  const ext = { "image/png": "png", "image/jpeg": "jpg", "image/gif": "gif", "image/webp": "webp" }[type] ?? "bin";
  const t = [now.getHours(), now.getMinutes(), now.getSeconds()].map((x) => String(x).padStart(2, "0")).join(".");
  return `Pasted image ${t}.${ext}`;
}
