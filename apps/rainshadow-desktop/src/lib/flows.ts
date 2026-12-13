// Pure helpers for the getting-in flows (first run, invite, join). No Svelte, no backend.

import { cleanLink, inviteFingerprint, inviteServer } from "./format";

export type LinkKind = "join" | "create" | "device" | "recover";

export interface ReadLink {
  /** Empty field. */
  empty: boolean;
  /** The cleaned link (whitespace and box lines removed). */
  link: string;
  kind: LinkKind | null;
  /** host[:port] the link names. */
  host: string | null;
  /** Inviter fingerprint (join links) or the other device's (device links), grouped hex. */
  fingerprint: string | null;
  /** Why it can't be used, in a sentence; null when it can. */
  problem: string | null;
}

/** One smart field: links say what they are (`/join?`, `/create?`, `/device?`, audit P3). */
export function readLink(text: string): ReadLink {
  const link = cleanLink(text);
  const empty = text.trim() === "";
  const base = { empty, link, kind: null, host: null, fingerprint: null };
  if (empty) return { ...base, problem: null };
  if (!link.startsWith("rainshadow://"))
    return { ...base, problem: "That isn't a rainshadow link. They start with rainshadow://" };
  const host = inviteServer(link);
  if (/^rainshadow:\/\/[^/?#]+\/join\?/.test(link)) {
    const fingerprint = inviteFingerprint(link);
    const v = /[?&]v=(\d+)/.exec(link)?.[1];
    if (v && v !== "3")
      return { ...base, host, kind: "join", problem: "This link is from a different version of rainshadow. Ask for a new one." };
    if (!fingerprint || !/[?&]s=/.test(link))
      return { ...base, host, kind: "join", problem: "This invite link is cut short. Copy the whole link again." };
    return { ...base, host, kind: "join", fingerprint, problem: null };
  }
  if (/^rainshadow:\/\/[^/?#]+\/device\?/.test(link)) {
    const fingerprint = inviteFingerprint(link);
    const v = /[?&]v=(\d+)/.exec(link)?.[1];
    if (v && v !== "3")
      return { ...base, host, kind: "device", problem: "This link is from a different version of rainshadow. Make a new one." };
    if (!fingerprint || !/[?&]s=/.test(link) || !/[?&]m=[A-Za-z0-9_-]+/.test(link))
      return { ...base, host, kind: "device", problem: "This device link is cut short. Copy the whole link again." };
    return { ...base, host, kind: "device", fingerprint, problem: null };
  }
  if (/^rainshadow:\/\/[^/?#]+\/recover\?/.test(link)) {
    const fingerprint = inviteFingerprint(link);
    const v = /[?&]v=(\d+)/.exec(link)?.[1];
    if (v && v !== "3")
      return { ...base, host, kind: "recover", problem: "This link is from a different version of rainshadow. Ask for a new one." };
    if (!fingerprint || !/[?&]s=/.test(link) || !/[?&]m=[A-Za-z0-9_-]+/.test(link))
      return { ...base, host, kind: "recover", problem: "This recovery link is cut short. Copy the whole link again." };
    return { ...base, host, kind: "recover", fingerprint, problem: null };
  }
  if (/^rainshadow:\/\/[^/?#]+\/create\?/.test(link)) {
    if (!/[?&]t=[A-Za-z0-9_-]+/.test(link))
      return { ...base, host, kind: "create", problem: "This creation link is cut short. Copy the whole link again." };
    return { ...base, host, kind: "create", problem: null };
  }
  return { ...base, host, problem: "rainshadow can't tell what this link is for. Invites contain /join?, creation links /create?, device links /device?, recovery links /recover?." };
}

/** Fingerprint as its groups of four, for large, unbreakable display. */
export function fpGroups(fp: string | null | undefined): string[] {
  if (!fp) return [];
  return fp.replace(/\s+/g, "").match(/.{1,4}/g) ?? [];
}

/** Waiting time at minute granularity ("under a minute", "2 min", "1 h 5 min"); never a ticker. */
export function waitedFor(ms: number): string {
  const m = Math.floor(Math.max(0, ms) / 60_000);
  if (m < 1) return "under a minute";
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
}

/** "today, 21:00" / "yesterday, 08:12" / "Monday, 20:14" / "2 Dec, 09:31". */
export function madeAt(ms: number, now: number = Date.now()): string {
  if (!ms) return "a while ago";
  const d = new Date(ms);
  const t = `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  const day = (x: number) => new Date(x).toDateString();
  if (day(ms) === day(now)) return `today, ${t}`;
  if (day(ms) === day(now - 86_400_000)) return `yesterday, ${t}`;
  if (now - ms < 6 * 86_400_000) return `${d.toLocaleDateString("en-GB", { weekday: "long" })}, ${t}`;
  return `${d.toLocaleDateString("en-GB", { day: "numeric", month: "short" })}, ${t}`;
}

export type ComparedState = "no" | "yes" | "changed";

/**
 * A member's compared mark (C18), whatever shape the DTO carries it in: a bare state
 * ("no" | "yes" | "changed"), or `{ state | kind, at_ms }`. Missing = never compared.
 */
export function comparedOf(m: unknown): { state: ComparedState; ms: number | null } {
  const c = (m as { compared?: unknown } | null)?.compared;
  const ms = (m as { compared_ms?: unknown } | null)?.compared_ms;
  const at = typeof ms === "number" ? ms : null;
  const norm = (v: unknown): ComparedState =>
    v === "yes" || v === true ? "yes" : v === "changed" || v === "key_changed" ? "changed" : "no";
  if (c && typeof c === "object") {
    const o = c as { state?: unknown; kind?: unknown; at_ms?: unknown };
    return { state: norm(o.state ?? o.kind), ms: typeof o.at_ms === "number" ? o.at_ms : at };
  }
  return { state: norm(c), ms: at };
}

/** The `#name` and `~tag` parts of a buffer title (`#offshore~n7edv4`). */
export function splitTag(title: string): { name: string; tag: string | null } {
  const i = title.indexOf("~");
  return i > 0 ? { name: title.slice(0, i), tag: title.slice(i) } : { name: title, tag: null };
}

/** Rough sealed-size bucket of a short text message (SPEC §5 buckets), for illustration. */
export function bucketFor(textBytes: number): string {
  const n = textBytes + 400; // MLS framing, signature and the app envelope, roughly
  for (const k of [0.5, 2, 8, 16, 32, 64, 256]) if (n <= k * 1024) return k < 1 ? "512 B" : `${k} KiB`;
  return `${Math.ceil(n / (256 * 1024)) * 256} KiB`;
}

/** Plain nick check before asking the core (which has the final word). */
export function nickProblem(nick: string): string | null {
  const n = nick.trim();
  if (!n) return "Pick a nick.";
  if (/\s/.test(n)) return "Nicks can't contain spaces.";
  if (n.length > 32) return "That's a long nick; 32 characters at most.";
  return null;
}
