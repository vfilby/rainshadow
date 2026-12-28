// Avatars (SPEC §8.14): the default orca's tint and a cache of picture blob URLs.

import type { Backend } from "./api";
import { errInfo } from "./errors";
import { sniffImage } from "./files";

/**
 * Disc colours of the default avatar. Shared with iOS and Android: keep the order and the
 * values exactly as they are.
 */
export const AVATAR_TINTS = ["#5b8fb9", "#5f9e8f", "#b9875b", "#8c7bb8", "#b86b7d", "#5a9bb0", "#9a9652", "#7d8b9e"] as const;

/**
 * The default avatar's tint slot: FNV-1a 32-bit over the UTF-8 bytes of the member ID string
 * (as given, not lowercased), mod 8. The same rule as the iOS and Android apps, so a member's
 * orca has one colour everywhere.
 */
export function avatarTintIndex(id: string): number {
  let h = 0x811c9dc5;
  for (const b of new TextEncoder().encode(id)) {
    h ^= b;
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h % AVATAR_TINTS.length;
}

export function avatarTint(id: string): string {
  return AVATAR_TINTS[avatarTintIndex(id)]!;
}

/** How long a picture that failed to load shows the default before we ask again. */
const RETRY_MS = 60_000;

// IDs are content hashes, so a cached URL never goes stale: nothing is evicted or revoked.
const urls = new Map<string, Promise<string>>();
const ready = new Map<string, string>();
const failedAt = new Map<string, number>();

/** A picture's blob URL if it has already loaded (so a re-rendered line doesn't flash the
 *  default first). */
export function cachedAvatarUrl(id: string): string | null {
  return ready.get(id) ?? null;
}

/** Blob URL of a picture by its content ID; null when it can't be had (show the default). */
export async function avatarUrl(backend: Backend, id: string, now: number = Date.now()): Promise<string | null> {
  const failed = failedAt.get(id);
  if (failed !== undefined && now - failed < RETRY_MS) return null;
  let p = urls.get(id);
  if (!p) {
    p = backend.avatarImage(id).then((buf) => {
      const bytes = new Uint8Array(buf);
      const type = sniffImage(bytes);
      if (!type) throw new Error("not a picture");
      return URL.createObjectURL(new Blob([bytes], { type }));
    });
    urls.set(id, p);
  }
  try {
    const url = await p;
    failedAt.delete(id);
    ready.set(id, url);
    return url;
  } catch {
    urls.delete(id);
    failedAt.set(id, now);
    return null;
  }
}

/** What the picture picker accepts; the core shrinks any of these to a small square. */
export const AVATAR_ACCEPT = "image/png,image/jpeg,image/gif,image/webp";

let input: HTMLInputElement | null = null;

/**
 * Ask for a picture with the system file picker; resolves to its bytes, or null when nothing
 * was picked. The webview reads the file and hands over bytes: it never names a path for the
 * backend to read.
 */
export function pickAvatarFile(): Promise<Uint8Array | null> {
  return new Promise((resolve) => {
    input?.remove();
    const el = document.createElement("input");
    el.type = "file";
    el.accept = AVATAR_ACCEPT;
    el.hidden = true;
    el.dataset.testid = "avatar-file";
    input = el;
    el.addEventListener("change", () => {
      const f = el.files?.[0];
      el.remove();
      if (!f) return resolve(null);
      f.arrayBuffer().then(
        (b) => resolve(new Uint8Array(b)),
        () => resolve(null),
      );
    });
    el.addEventListener("cancel", () => {
      el.remove();
      resolve(null);
    });
    document.body.append(el);
    el.click();
  });
}

/** What changing or removing my picture needs from the app (AppState has all of it). */
export interface AvatarHost {
  setAvatar(bytes: Uint8Array): Promise<void>;
  clearAvatar(): Promise<void>;
  toast(text: string): void;
}

const errMessage = (e: unknown): string => errInfo(e).text;

/** Pick a picture and make it mine on every network; says how it went in a toast. */
export async function changeMyAvatar(app: AvatarHost, bytes?: Uint8Array | null): Promise<boolean> {
  const b = bytes ?? (await pickAvatarFile());
  if (!b) return false;
  try {
    await app.setAvatar(b);
    app.toast("picture changed on every network");
    return true;
  } catch (e) {
    app.toast(`couldn't change your picture: ${errMessage(e)}`);
    return false;
  }
}

/** Back to the default picture on every network; says how it went in a toast. */
export async function removeMyAvatar(app: AvatarHost): Promise<boolean> {
  try {
    await app.clearAvatar();
    app.toast("picture removed on every network");
    return true;
  } catch (e) {
    app.toast(`couldn't remove your picture: ${errMessage(e)}`);
    return false;
  }
}

/** Tests only: forget every cached picture. */
export function resetAvatarCache(): void {
  for (const p of urls.values()) p.then((u) => URL.revokeObjectURL(u)).catch(() => {});
  urls.clear();
  ready.clear();
  failedAt.clear();
}
