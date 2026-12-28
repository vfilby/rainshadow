// Small real files for the mock backend, made in code so nothing binary is checked in:
// a one-second tone (WAV) and a three-page PDF, so the card's player and page preview have
// something true to play and render.

/** One second of a soft 440 Hz tone with a fade in and out: 8 kHz, 8-bit mono WAV. */
export function toneWav(seconds = 1, hz = 440, rate = 8000): Uint8Array {
  const n = Math.round(seconds * rate);
  const b = new Uint8Array(44 + n);
  const v = new DataView(b.buffer);
  const str = (at: number, s: string) => [...s].forEach((c, i) => (b[at + i] = c.charCodeAt(0)));
  str(0, "RIFF");
  v.setUint32(4, 36 + n, true);
  str(8, "WAVE");
  str(12, "fmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true); // PCM
  v.setUint16(22, 1, true); // mono
  v.setUint32(24, rate, true);
  v.setUint32(28, rate, true); // bytes per second
  v.setUint16(32, 1, true); // block align
  v.setUint16(34, 8, true); // bits per sample
  str(36, "data");
  v.setUint32(40, n, true);
  const fade = rate / 20;
  for (let i = 0; i < n; i++) {
    const env = Math.min(1, i / fade, (n - i) / fade);
    b[44 + i] = 128 + Math.round(60 * env * Math.sin((2 * Math.PI * hz * i) / rate));
  }
  return b;
}

/** A plain PDF (Helvetica, lines and boxes): one page per entry, a title and some lines each. */
export function pagesPdf(pages: Array<{ title: string; lines: string[] }>): Uint8Array {
  const esc = (s: string) => s.replace(/[\\()]/g, (c) => `\\${c}`);
  const objs: string[] = [];
  const kids: number[] = [];
  // 1: catalog, 2: pages, 3: font; then a page and its content stream per page.
  objs[1] = "<< /Type /Catalog /Pages 2 0 R >>";
  objs[3] = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
  pages.forEach((p, i) => {
    const page = 4 + i * 2;
    kids.push(page);
    const ops = [
      "0.93 0.94 0.96 rg 0 742 612 50 re f",
      "0.2 0.22 0.28 RG 1.2 w 72 600 200 110 re S 300 600 240 110 re S",
      "72 600 m 272 710 l S 300 655 m 540 655 l S",
      "0.35 0.45 0.62 rg 330 560 80 24 re f",
      "0.2 0.22 0.28 RG 0.8 w 72 120 468 230 re S 72 300 m 540 300 l S 306 120 m 306 300 l S",
      "0.55 0.62 0.74 rg 96 150 186 120 re f 330 150 186 60 re f",
      `BT /F1 26 Tf 0.1 0.1 0.12 rg 72 756 Td (${esc(p.title)}) Tj ET`,
      `BT /F1 10 Tf 0.4 0.4 0.45 rg 470 758 Td (page ${i + 1} of ${pages.length}) Tj ET`,
      ...p.lines.map((l, j) => `BT /F1 15 Tf 0.15 0.15 0.18 rg 72 ${520 - j * 24} Td (${esc(l)}) Tj ET`),
    ].join("\n");
    objs[page] = `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents ${page + 1} 0 R >>`;
    objs[page + 1] = `<< /Length ${ops.length} >>\nstream\n${ops}\nendstream`;
  });
  objs[2] = `<< /Type /Pages /Kids [${kids.map((k) => `${k} 0 R`).join(" ")}] /Count ${kids.length} >>`;
  let out = "%PDF-1.4\n";
  const offsets: number[] = [];
  for (let i = 1; i < objs.length; i++) {
    offsets[i] = out.length;
    out += `${i} 0 obj\n${objs[i]}\nendobj\n`;
  }
  const xref = out.length;
  out += `xref\n0 ${objs.length}\n0000000000 65535 f \n`;
  for (let i = 1; i < objs.length; i++) out += `${String(offsets[i]).padStart(10, "0")} 00000 n \n`;
  out += `trailer\n<< /Size ${objs.length} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return new TextEncoder().encode(out); // ASCII only, so offsets are byte offsets
}

export const KELP_SURVEY_PDF = (): Uint8Array =>
  pagesPdf([
    { title: "Kelp survey", lines: ["Bull kelp, about 400 stipes.", "Eelgrass, two plots.", "Herring roe on the north reef."] },
    { title: "Sightings", lines: ["J pod, north past Lime Kiln at dawn.", "K pod, foraging off the west side.", "L pod, not seen this week."] },
    { title: "Next steps", lines: ["1. Count the north bed again at low tide.", "2. Log the herring spawn.", "3. Send the hydrophone clips to the pod."] },
  ]);

/** CRC-32 (PNG chunks). */
function crc32(b: Uint8Array): number {
  let c = 0xffffffff;
  for (const x of b) {
    c ^= x;
    for (let k = 0; k < 8; k++) c = c & 1 ? (c >>> 1) ^ 0xedb88320 : c >>> 1;
  }
  return (c ^ 0xffffffff) >>> 0;
}

/**
 * A small RGB PNG drawn by `px(x, y)`, stored without compression (one zlib "stored" block,
 * so `size` up to about 140). For sample avatars.
 */
export function drawnPng(size: number, px: (x: number, y: number) => [number, number, number]): Uint8Array {
  const raw = new Uint8Array(size * (1 + size * 3));
  let o = 0;
  for (let y = 0; y < size; y++) {
    raw[o++] = 0; // filter: none
    for (let x = 0; x < size; x++) for (const v of px(x, y)) raw[o++] = Math.max(0, Math.min(255, Math.round(v)));
  }
  let a = 1;
  let b = 0;
  for (const x of raw) {
    a = (a + x) % 65521;
    b = (b + a) % 65521;
  }
  const z = new Uint8Array(2 + 5 + raw.length + 4);
  const zv = new DataView(z.buffer);
  z.set([0x78, 0x01, 0x01], 0); // zlib header, then one final stored block
  zv.setUint16(3, raw.length, true);
  zv.setUint16(5, ~raw.length & 0xffff, true);
  z.set(raw, 7);
  zv.setUint32(7 + raw.length, ((b << 16) | a) >>> 0);
  const chunk = (type: string, data: Uint8Array) => {
    const c = new Uint8Array(12 + data.length);
    const v = new DataView(c.buffer);
    v.setUint32(0, data.length);
    c.set([...type].map((ch) => ch.charCodeAt(0)), 4);
    c.set(data, 8);
    v.setUint32(8 + data.length, crc32(c.subarray(4, 8 + data.length)));
    return c;
  };
  const ihdr = new Uint8Array(13);
  const iv = new DataView(ihdr.buffer);
  iv.setUint32(0, size);
  iv.setUint32(4, size);
  ihdr.set([8, 2, 0, 0, 0], 8); // 8-bit RGB
  const parts = [
    new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", z),
    chunk("IEND", new Uint8Array()),
  ];
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

/** Sample avatar: a pale moon over the night sea. */
export const MOON_PNG = (): Uint8Array =>
  drawnPng(48, (x, y) => (Math.hypot(x - 31, y - 17) < 9 ? [236, 232, 214] : [20 + y * 2, 38 + y * 3, 66 + y * 3]));

/** Sample avatar: a dorsal fin against a sunset. */
export const FIN_PNG = (): Uint8Array =>
  drawnPng(48, (x, y) => (y > 18 && x > 16 + (y - 18) * 0.15 && x < 22 + (y - 18) * 0.9 ? [18, 18, 24] : [232 - y * 2, 142 - y, 92 + y]));
