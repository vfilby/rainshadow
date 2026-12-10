import { describe, expect, it } from "vitest";
import type { ChatLineDto } from "./api";
import {
  audience,
  buildRows,
  derivedSeam,
  fileExpiry,
  reactionText,
  seamText,
  selectAction,
  selectKeys,
  splitMention,
  threadHint,
  unreadLabel,
  weatherSentence,
  type RowLine,
} from "./conversation";

const T0 = new Date(2026, 11, 9, 18, 0).getTime();
const MIN = 60_000;
let seq = 0;

function line(nick: string, atMin: number, o: Partial<ChatLineDto> & { local?: boolean } = {}): RowLine {
  const s = seq++;
  return {
    id: o.kind === "notice" ? null : `${s}`.padStart(64, "0"),
    buffer: { kind: "channel", network: "n", id: "g" },
    from: o.kind === "notice" ? null : `m-${nick}`,
    nick,
    ts_ms: T0 + atMin * MIN,
    kind: "privmsg",
    text: "hi",
    reply_to: null,
    reply_count: 0,
    edited: false,
    reactions: [],
    mine: false,
    mentions_me: false,
    seq: s,
    state: "sent",
    failure: null,
    file: null,
    change: null,
    for_you: null,
    _k: `s${s}`,
    ...o,
  };
}
const notice = (marker: string, text: string, atMin: number) => line(marker, atMin, { kind: "notice", text });

describe("run grouping", () => {
  it("one head per run: same sender, under 5 minutes, nothing between", () => {
    const ls = [line("muninn", 0), line("muninn", 1), line("muninn", 4), line("corvus", 5), line("muninn", 6)];
    const rows = buildRows(ls, { density: "letter" }).filter((r) => r.type === "line");
    expect(rows.map((r) => r.type === "line" && r.head)).toEqual([true, false, false, true, true]);
  });

  it("a gap of 5 minutes or more starts a new run", () => {
    const rows = buildRows([line("muninn", 0), line("muninn", 5)], { density: "letter" }).filter((r) => r.type === "line");
    expect(rows.map((r) => r.type === "line" && r.head)).toEqual([true, true]);
  });

  it("a day change, the unread line, an event or a /me breaks the run", () => {
    const a = line("muninn", 0);
    const b = line("muninn", 1);
    const c = line("muninn", 2, { kind: "action" });
    const d = line("muninn", 3);
    const e = notice("--", "muninn has changed the topic to: x", 3);
    const f = line("muninn", 4);
    const rows = buildRows([a, b, c, d, e, f], { density: "letter", dividerKey: b._k });
    expect(rows.map((r) => r.type + (r.type === "line" ? (r.head ? "*" : "") : ""))).toEqual([
      "day",
      "line*",
      "unread",
      "line*",
      "line*",
      "line*",
      "weather",
      "line*",
    ]);
    const next = line("muninn", 24 * 60 + 1);
    const r2 = buildRows([a, next], { density: "letter" });
    expect(r2.map((r) => r.type)).toEqual(["day", "line", "day", "line"]);
  });

  it("Log: every line is a head and notices aren't folded", () => {
    const ls = [line("muninn", 0), line("muninn", 1), notice("-->", "poe joined #lore", 2), notice("--", "poe is now known as edgar", 2)];
    const rows = buildRows(ls, { density: "log" });
    expect(rows.map((r) => r.type)).toEqual(["day", "line", "line", "line", "line"]);
    expect(rows.every((r) => r.type !== "line" || r.head)).toBe(true);
  });
});

describe("weather folding", () => {
  it("adjacent notices fold into one line with a sentence", () => {
    const ls = [
      notice("-->", "poe has joined #lore", 0),
      notice("--", "muninn has changed the topic to: Nevermore", 1),
      line("muninn", 2),
    ];
    const rows = buildRows(ls, { density: "letter" });
    expect(rows.map((r) => r.type)).toEqual(["day", "weather", "line"]);
    const w = rows[1]!;
    expect(w.type === "weather" && weatherSentence(w.lines)).toBe("poe joined · muninn set the topic to “Nevermore”");
  });

  it("speech between notices splits the fold", () => {
    const rows = buildRows([notice("--", "a", 0), line("x", 1), notice("--", "b", 2)], { density: "letter" });
    expect(rows.map((r) => r.type)).toEqual(["day", "weather", "line", "weather"]);
  });

  it("client info lines (command output) never fold", () => {
    const rows = buildRows([notice("--", "a", 0), notice("--", "help output", 0)].map((l, i) => (i ? { ...l, local: true } : l)), {
      density: "letter",
    });
    expect(rows.map((r) => r.type)).toEqual(["day", "weather", "line"]);
  });

  it("membership changes in channels are seams, never folded", () => {
    const ls = [
      notice("--", "muninn has changed the topic to: x", 0),
      notice("-->", "poe has joined #general", 1),
      notice("<--", "lenore has left #general (off to #lore)", 2),
      notice("-->", "huginn has joined #general", 3),
    ];
    const rows = buildRows(ls, { density: "letter", channel: true, myNick: "huginn" });
    expect(rows.map((r) => r.type)).toEqual(["day", "weather", "seam", "seam", "seam"]);
    const seams = rows.filter((r) => r.type === "seam").map((r) => r.type === "seam" && r.seam.action);
    expect(seams).toEqual(["joined", "left", "you_joined"]);
    // outside channels the same notices are weather
    expect(buildRows(ls, { density: "letter" }).map((r) => r.type)).toEqual(["day", "weather"]);
  });

  it("core seams (C16) win over derived ones, in any buffer", () => {
    const change = { kind: "added", member: "m", nick: "poe", me: false, actor: "a", actor_nick: "muninn", reason: null, can_read: 5, in_progress: false } as const;
    const l: RowLine = { ...notice("--", "poe has joined #nest", 0), change };
    const rows = buildRows([l], { density: "log" });
    const r1 = rows[1]!;
    expect(r1.type === "seam" && r1.seam).toMatchObject({ action: "added", actor: "muninn", can_read: 5 });
    const removing: RowLine = { ...l, change: { ...change, kind: "removing", in_progress: true } };
    const r2 = buildRows([removing], { density: "letter" });
    const s2 = r2[1]!;
    expect(s2.type === "seam" && seamText(s2.seam, "#nest").head).toBe("removing poe…");
  });
});

describe("sentences", () => {
  it("unread line", () => {
    expect(unreadLabel(3, new Date(2026, 11, 9, 18, 20).getTime())).toBe("3 new since you stepped away at 18:20");
    expect(unreadLabel(3, null)).toBe("3 new");
  });

  it("seams say who can read and what stays", () => {
    const s = seamText({ action: "added", nick: "poe", actor: "muninn", reason: null, can_read: 5, earlier: 38 }, "#nest");
    expect(s.head).toBe("muninn added poe. 5 can read from here on.");
    expect(s.after).toContain("The 38 messages above stay");
    const left = seamText(derivedSeam(notice("<--", "lenore has left #nest (off to #lore)", 0), "huginn")!, "#nest");
    expect(left.head).toBe("lenore left #nest (“off to #lore”).");
    expect(left.after).toContain("Nothing after this line reaches lenore");
    expect(seamText({ action: "joined", nick: "poe", actor: null, reason: null, can_read: null, earlier: null }, "#x").after).toContain(
      "Earlier messages stay",
    );
  });

  it("thread hint", () => {
    expect(threadHint({ count: 3, nicks: ["corvus", "poe", "corvus"], lastMs: new Date(2026, 11, 9, 18, 51).getTime(), fresh: 1, following: true })).toBe(
      "3 replies · corvus, poe · last 18:51 · 1 new · following",
    );
    expect(threadHint({ count: 1, nicks: [] })).toBe("1 reply");
  });

  it("reactions name people up to three", () => {
    expect(reactionText("🪶", ["huginn", "muninn"], "huginn")).toEqual({ shown: "muninn, you", label: "🪶 from muninn and you" });
    expect(reactionText("👀", ["a", "b", "c", "d"], null).shown).toBe("4");
  });

  it("mentions split on the word only", () => {
    expect(splitMention("huginn: look, huginnish huginn", "huginn")).toEqual([
      { text: "huginn", hit: true },
      { text: ": look, huginnish ", hit: false },
      { text: "huginn", hit: true },
    ]);
    expect(splitMention("nothing", "huginn")).toEqual([{ text: "nothing", hit: false }]);
  });

  it("file expiry", () => {
    const sent = new Date(2026, 11, 9).getTime();
    expect(fileExpiry(sent, 14 * 86400, true, sent)).toBe("On the server until 23 Dec, then only in copies people opened. Kept on this Mac.");
    expect(fileExpiry(sent, 14 * 86400, false, sent + 15 * 86400_000)).toBe("Gone from the server on 23 Dec.");
  });

  it("audience line", () => {
    const a = audience({ kind: "channel", others: ["poe", "corvus", "muninn"], closed: true, title: "#nest~n7edv4", network: "corvidae" });
    expect(a?.names).toEqual(["corvus", "muninn", "poe"]);
    expect(a?.fact).toBe("nobody else on corvidae knows #nest exists");
    const big = audience({ kind: "channel", others: Array.from({ length: 22 }, (_, i) => `n${i}`), title: "#g", network: "c" });
    expect(big?.more).toBe(23);
    expect(audience({ kind: "query", others: ["muninn"], title: "muninn", network: "c" })?.fact).toBe("only muninn");
  });
});

describe("select mode keys", () => {
  const theirs = { mine: false, id: "ab", hasThread: true };
  const mine = { mine: true, id: "cd", hasThread: false };
  it("arrows move, Esc leaves", () => {
    expect(selectAction({ key: "ArrowUp" }, theirs)).toBe("up");
    expect(selectAction({ key: "ArrowDown", altKey: true }, theirs)).toBe("down");
    expect(selectAction({ key: "Escape" }, theirs)).toBe("exit");
  });
  it("single letters by code, so other layouts work", () => {
    expect(selectAction({ key: "r", code: "KeyR" }, theirs)).toBe("reply");
    expect(selectAction({ key: "t", code: "KeyT" }, theirs)).toBe("thread");
    expect(selectAction({ key: "y", code: "KeyY" }, theirs)).toBe("copy");
    expect(selectAction({ key: "z", code: "KeyY" }, theirs)).toBe("copy"); // QWERTZ
    expect(selectAction({ key: "+", code: "Equal", shiftKey: true }, theirs)).toBe("react");
    expect(selectAction({ key: "u", code: "KeyU" }, theirs)).toBe("unread");
  });
  it("edit only on my lines; info on any; unread only on others'", () => {
    expect(selectAction({ key: "e", code: "KeyE" }, theirs)).toBeNull();
    expect(selectAction({ key: "e", code: "KeyE" }, mine)).toBe("edit");
    expect(selectAction({ key: "i", code: "KeyI" }, mine)).toBe("why");
    expect(selectAction({ key: "i", code: "KeyI" }, theirs)).toBe("why");
    expect(selectAction({ key: "u", code: "KeyU" }, mine)).toBeNull();
  });
  it("modified keys and notices pass through", () => {
    expect(selectAction({ key: "r", code: "KeyR", metaKey: true }, theirs)).toBeNull();
    expect(selectAction({ key: "r", code: "KeyR" }, { mine: false, id: null, hasThread: false })).toBeNull();
  });
  it("s saves and o opens, only on a line with a file", () => {
    const file = { ...theirs, hasFile: true };
    expect(selectAction({ key: "s", code: "KeyS" }, file)).toBe("save");
    expect(selectAction({ key: "o", code: "KeyO" }, file)).toBe("open");
    expect(selectAction({ key: "s", code: "KeyS" }, theirs)).toBeNull();
    expect(selectAction({ key: "o", code: "KeyO" }, mine)).toBeNull();
    expect(selectAction({ key: "S", code: "KeyS", shiftKey: true }, file)).toBeNull();
    expect(selectKeys({ ...theirs, file: {} }).slice(-2)).toEqual([
      { key: "s", word: "save", on: true },
      { key: "o", word: "open", on: true },
    ]);
    expect(selectKeys({ ...theirs, file: null }).map((k) => k.key)).not.toContain("s");
  });
  it("mode line dims keys that don't apply", () => {
    const on = selectKeys(theirs).filter((k) => k.on).map((k) => k.key);
    expect(on).toEqual(["r", "t", "+", "y", "u", "i"]);
  });
});
