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

export const SCHEMATICS_PDF = (): Uint8Array =>
  pagesPdf([
    { title: "Nest schematics", lines: ["Outer ring: woven alder, 60 cm across.", "Inner cup: moss and wool, 22 cm.", "Entrance faces east, away from the wind."] },
    { title: "Materials", lines: ["Alder twigs, about 400.", "Moss, two sacks.", "Wool from the south pasture."] },
    { title: "Build order", lines: ["1. Platform on the fork of the oak.", "2. Outer ring, then the cup.", "3. Line it the night before the frost."] },
  ]);
