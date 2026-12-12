import { describe, expect, it } from "vitest";
import protoFiles from "../../../../crates/rainshadow-proto/src/files.rs?raw";
import { KELP_SURVEY_PDF, toneWav } from "./api/fixtures";
import { clock, mediaKind, mimeFor, OPENABLE_EXTS, openableName, sniffAudio, sniffImage, sniffPdf } from "./files";

const b = (...x: number[]) => Uint8Array.from(x);
const s = (x: string) => new TextEncoder().encode(x);

describe("files", () => {
  it("sniffs audio by magic bytes like the core", () => {
    expect(sniffAudio(s("ID3\x04\0"))).toBe("audio/mpeg");
    expect(sniffAudio(b(0xff, 0xfb, 0x90, 0))).toBe("audio/mpeg");
    expect(sniffAudio(b(0xff, 0xf1, 0x50, 0x80))).toBe("audio/aac");
    expect(sniffAudio(s("RIFF\0\0\0\0WAVEfmt "))).toBe("audio/wav");
    expect(sniffAudio(s("RIFF\0\0\0\0WEBPVP8 "))).toBeNull();
    expect(sniffAudio(s("\0\0\0\x20ftypM4A \0"))).toBe("audio/mp4");
    expect(sniffAudio(s("\0\0\0\x20ftypisom\0"))).toBeNull();
    expect(sniffAudio(s("OggS\0"))).toBe("audio/ogg");
    expect(sniffAudio(s("fLaC\0"))).toBe("audio/flac");
    expect(sniffAudio(b(0xff, 0xd8, 0xff, 0xe0))).toBeNull();
    expect(sniffPdf(s("%PDF-1.4"))).toBe(true);
    expect(sniffPdf(s(" %PDF-1.4"))).toBe(false);
  });

  it("the mock's fixtures are what they claim", () => {
    const wav = toneWav();
    expect(sniffAudio(wav)).toBe("audio/wav");
    expect(wav.length).toBe(44 + 8000);
    const pdf = KELP_SURVEY_PDF();
    expect(sniffPdf(pdf)).toBe(true);
    expect(sniffImage(pdf)).toBeNull();
    // the xref offsets point at the objects
    const text = new TextDecoder().decode(pdf);
    const at = Number(/startxref\n(\d+)/.exec(text)![1]);
    expect(text.slice(at, at + 4)).toBe("xref");
    const first = Number(/0000000000 65535 f \n(\d{10})/.exec(text)![1]);
    expect(text.slice(first, first + 7)).toBe("1 0 obj");
  });

  it("what a card offers, by claim (the bytes decide later)", () => {
    expect(mediaKind("a.pdf", "application/octet-stream")).toBe("pdf");
    expect(mediaKind("voice.opus", mimeFor("voice.opus"))).toBe("audio");
    expect(mediaKind("a.png", "image/png")).toBeNull();
    expect(openableName("a.pdf")).toBe(true);
    expect(openableName("Installer.app")).toBe(false);
    expect(openableName("Makefile")).toBe(false);
    expect(openableName("run.command")).toBe(false);
    expect(openableName("a.zip")).toBe(false);
    expect(openableName("budget.xlsx")).toBe(false);
    expect(openableName("clip.mkv")).toBe(false);
    expect(openableName("/Users/mock/Downloads/x.MP3")).toBe(true);
    expect(clock(0)).toBe("0:00");
    expect(clock(61.7)).toBe("1:01");
    expect(clock(NaN)).toBe("0:00");
  });
});

describe("pdf.js options", () => {
  it("open untrusted PDFs with nothing to fetch, no XFA, no OS font parsing", async () => {
    const { PDF_OPTIONS } = await import("./pdf");
    expect(PDF_OPTIONS).toMatchObject({ useWorkerFetch: false, enableXfa: false, disableFontFace: true, useSystemFonts: false });
    for (const k of ["url", "cMapUrl", "standardFontDataUrl", "iccUrl", "wasmUrl", "docBaseUrl"]) expect(PDF_OPTIONS).not.toHaveProperty(k);
  });
});

describe("Open's allow-list", () => {
  it("is the core's (rainshadow_proto::files::OPENABLE_EXTS), which the bridge and the TUI use", () => {
    const body = /pub const OPENABLE_EXTS: &\[&str\] = &\[([\s\S]*?)\];/.exec(protoFiles)![1]!;
    expect([...body.matchAll(/"([a-z0-9]+)"/g)].map((m) => m[1])).toEqual(OPENABLE_EXTS);
  });
});
