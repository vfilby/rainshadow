// Friendly error text. Core and bridge errors are precise but technical
// ("transport: network error: error sending request for url (…): … os error 65 …").
// Users see a short sentence; the raw text stays available behind a disclosure.

import { isMac } from "./platform";

export interface ErrInfo {
  /** One short sentence for the UI. */
  text: string;
  /** The raw message, when it differs from `text` (shown in a "Details" disclosure). */
  detail: string | null;
  /** The failure means the server can't be reached right now (show the offline wording). */
  offline: boolean;
}

function raw(e: unknown): { kind: string | null; message: string } {
  if (e && typeof e === "object") {
    const o = e as { kind?: unknown; message?: unknown };
    if ("message" in o) return { kind: o.kind != null ? String(o.kind) : null, message: String(o.message) };
  }
  return { kind: null, message: String(e) };
}

const NETWORK = /transport: network error|error sending request|tcp connect error|connection refused|no route to host|timed out|dns error|failed to lookup/i;

/** Classify one raw error message (or a rejection) into friendly text. */
export function errInfo(e: unknown): ErrInfo {
  const { kind, message } = raw(e);
  const m = message.trim();
  const host = /url \(https?:\/\/([^/:)]+)/i.exec(m)?.[1] ?? null;
  const where = host ? ` ${host}` : " the server";

  if (kind === "offline") {
    // Core's Offline errors are display-ready ("mini:7878 is offline; /join needs the
    // server, try again when it's back"); say "offline" up front if core didn't.
    const generic = "You're offline. This needs the server; try again when it's back.";
    const text = !m || m === "offline" ? generic : /offline/i.test(m) ? m : `You're offline: ${m}`;
    return { text, detail: null, offline: true };
  }
  if (NETWORK.test(m)) {
    let text = `Can't reach${where}.`;
    if (isMac() && /local network/i.test(m)) text += " macOS may be blocking local network access for rainshadow (see Details).";
    else if (/connection refused/i.test(m)) text += " Is the server running?";
    else text += " Check the server and your network.";
    return { text, detail: m, offline: true };
  }
  if (/creation ticket/i.test(m)) {
    return { text: "The server refused this creation link: it's unknown, already used or expired. Ask the server's owner for a new one.", detail: m, offline: false };
  }
  if (/unauthorized/i.test(m)) {
    return { text: "The server refused this network's write key. rainshadow rekeys on its own after a rotation; if it keeps failing, you may have been removed from the network.", detail: m, offline: false };
  }
  if (/^transport: /i.test(m)) {
    return { text: "The server returned an error.", detail: m, offline: false };
  }
  return { text: m, detail: null, offline: false };
}

/** Is this raw core/bridge error about connectivity (covered by the offline banner)? */
export function isNetworkError(e: unknown): boolean {
  return errInfo(e).offline;
}
