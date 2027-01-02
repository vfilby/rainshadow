import { describe, expect, it } from "vitest";
import {
  chanName,
  cleanLink,
  creationTicket,
  fuzzyScore,
  groupHex,
  hhmm,
  inviteFingerprint,
  inviteServer,
  isCreationLink,
  lineMentionsMe,
  lineTime,
  timeColumn,
  linkParts,
  mentions,
  nickColorIndex,
  snippet,
} from "./format";
import type { ChatLineDto } from "./api";

describe("nickColorIndex", () => {
  it("matches the TUI's FNV-1a slots (crates/rainshadow-tui/src/format.rs)", () => {
    // Reference values computed with the TUI's algorithm (lowercase UTF-8, FNV-1a, mod 12).
    const want: Record<string, number> = {
      tahlequah: 10,
      blackberry: 0,
      ruffles: 8,
      granny: 6,
      scarlet: 1,
      sentinel: 5,
      Bob: 8,
      "Zoë": 4,
    };
    for (const [nick, slot] of Object.entries(want)) expect(nickColorIndex(nick), nick).toBe(slot);
  });

  it("is case-insensitive", () => {
    expect(nickColorIndex("BLACKBERRY")).toBe(nickColorIndex("blackberry"));
  });
});

describe("mentions", () => {
  it("matches whole nicks, case-insensitively", () => {
    expect(mentions("tahlequah: look", "tahlequah")).toBe(true);
    expect(mentions("hey TAHLEQUAH!", "tahlequah")).toBe(true);
    expect(mentions("tahlequahx says hi", "tahlequah")).toBe(false);
    expect(mentions("not-tahlequah here", "tahlequah")).toBe(false);
    expect(mentions("", "tahlequah")).toBe(false);
  });

  it("escapes regex characters in nicks", () => {
    expect(mentions("ping [bot]", "[bot]")).toBe(true);
    expect(mentions("ping b.t", "b+t")).toBe(false);
  });

  it("prefers core's mentions_me", () => {
    const base = { mine: false, kind: "privmsg", text: "no nick here" } as ChatLineDto;
    expect(lineMentionsMe({ ...base, mentions_me: true }, "tahlequah")).toBe(true);
    expect(lineMentionsMe({ ...base, mentions_me: false, text: "tahlequah" }, "tahlequah")).toBe(false);
    expect(lineMentionsMe({ ...base, mine: true, mentions_me: true }, "tahlequah")).toBe(false);
  });
});

describe("invite links", () => {
  const link = "rainshadow://127.0.0.1:7878/join?v=3&tls=0&s=rK91ninlvZe0LrKJZ4HImUTBPRZkbS5F-qkVoEvSFsY&fp=Wsb4oHXKp4LPeECH2HAqDA";

  it("cleans a wrapped terminal copy", () => {
    const mangled =
      "rainshadow://127.0.0.1:7878/join?v=3&tls=0       │\n                     │      │ &s=rK91ninlvZe0LrKJZ4HImUTBPRZkbS5F-qkVoEvSFsY&fp=Wsb4oH       │\n   │ XKp4LPeECH2HAqDA";
    expect(cleanLink(mangled)).toBe(link);
    expect(cleanLink(`junk before ${link}`)).toBe(link);
  });

  it("stops at words after the link", () => {
    expect(cleanLink(`/network create ${link} Day2 vince`)).toBe(link);
    expect(cleanLink(`  ${link}  \n`)).toBe(link);
    expect(cleanLink(`${link.slice(0, 50)}\n    ${link.slice(50)} Day2`)).toBe(link);
  });

  it("extracts the inviter fingerprint as grouped hex and the server", () => {
    const fp = inviteFingerprint(link)!;
    expect(fp).toMatch(/^([0-9a-f]{4} ){7}[0-9a-f]{4}$/);
    expect(inviteServer(link)).toBe("127.0.0.1:7878");
    expect(inviteFingerprint("rainshadow://x/join?v=3")).toBeNull();
    expect(isCreationLink(link)).toBe(false);
  });

  it("recognises creation links and their server and ticket", () => {
    const c = "rainshadow://chat.example:8443/create?v=3&tls=1&t=Tk_9-a";
    expect(isCreationLink(c)).toBe(true);
    expect(isCreationLink(`  ${c.slice(0, 30)} │\n │ ${c.slice(30)}`)).toBe(true);
    expect(creationTicket(c)).toBe("Tk_9-a");
    expect(inviteServer(c)).toBe("chat.example:8443");
    expect(creationTicket("rainshadow://h/create?v=3&tls=0")).toBeNull();
    expect(creationTicket(link)).toBeNull();
  });
});

describe("misc", () => {
  it("fuzzyScore ranks prefix and word-start matches higher", () => {
    expect(fuzzyScore("gen", "#general")).not.toBeNull();
    expect(fuzzyScore("xyz", "#general")).toBeNull();
    expect(fuzzyScore("wat", "#watch")!).toBeGreaterThan(fuzzyScore("wat", "orca-watch")!);
    expect(fuzzyScore("", "anything")).toBe(0);
  });

  it("formats", () => {
    expect(groupHex("5ac6f8a075caa782")).toBe("5ac6 f8a0 75ca a782");
    expect(chanName(" General ")).toBe("#general");
    expect(chanName("#ops")).toBe("#ops");
    expect(snippet("a\n  b   c", 80)).toBe("a b c");
    expect(snippet("x".repeat(100), 10)).toHaveLength(10);
    expect(hhmm(new Date(2026, 0, 1, 7, 5).getTime())).toBe("07:05");
  });

  it("splits links out of text without fetching them", () => {
    expect(linkParts("see https://example.com/x and more")).toEqual([
      { text: "see ", url: false },
      { text: "https://example.com/x", url: true },
      { text: " and more", url: false },
    ]);
  });
});

describe("lineTime", () => {
  const now = new Date(2026, 11, 27, 16, 30).getTime();

  it("is just the time for today", () => {
    expect(lineTime(new Date(2026, 11, 27, 14, 2).getTime(), now)).toBe("14:02");
    expect(lineTime(new Date(2026, 11, 27, 0, 5).getTime(), now)).toBe("00:05");
  });

  it("adds the date for earlier days, without this year", () => {
    const t = lineTime(new Date(2026, 11, 26, 14, 2).getTime(), now);
    expect(t).toContain("14:02");
    expect(t).toContain("26");
    expect(t).not.toContain("2026");
    expect(t).toBe(new Date(2026, 11, 26, 14, 2).toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hourCycle: "h23" }));
  });

  it("widens Log's time column only for dated stamps", () => {
    expect(timeColumn(["14:02", "09:15"])).toBeNull();
    expect(timeColumn(["14:02", "Dec 26, 14:02"])).toBe("max(3.4em, calc(13 * 0.62 * var(--text-xs, 11px)))");
    expect(timeColumn(["12月26日 14:02"])).toContain("calc(14 *");
  });

  it("adds the year for other years, in 24-hour time", () => {
    const t = lineTime(new Date(2025, 0, 3, 19, 5).getTime(), now);
    expect(t).toContain("2025");
    expect(t).toContain("19:05");
  });
});
