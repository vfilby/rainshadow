// A link as a QR code, drawn as one SVG path. Used for device links (`/device link`): the
// iPhone app scans `rainshadow://` codes in Join a network.

import qrcode from "qrcode-generator";

export interface Qr {
  /** Modules per side, quiet zone included (the SVG viewBox is `0 0 size size`). */
  size: number;
  /** Path data for the dark modules, one unit per module. */
  path: string;
}

/** Modules of quiet zone on each side; the standard asks for 4. */
export const QUIET = 4;

/**
 * Encode `text` (byte mode, error correction M, the smallest version that fits). Throws when
 * the text is too long for a QR code (far beyond any link we make).
 */
export function qr(text: string): Qr {
  const code = qrcode(0, "M");
  code.addData(text, "Byte");
  code.make();
  const n = code.getModuleCount();
  let path = "";
  for (let r = 0; r < n; r++) {
    for (let c = 0; c < n; c++) {
      if (!code.isDark(r, c)) continue;
      let w = 1;
      while (c + w < n && code.isDark(r, c + w)) w++;
      path += `M${c + QUIET} ${r + QUIET}h${w}v1h-${w}z`;
      c += w;
    }
  }
  return { size: n + 2 * QUIET, path };
}
