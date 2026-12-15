import { describe, expect, it } from "vitest";
import { emojiFor, emojiQueryAt, searchEmoji, shortcodeAt } from "./emoji";

describe("emoji short names", () => {
  it("knows the shortcodes people type and the Unicode names", () => {
    expect(emojiFor("joy")).toBe("😂");
    expect(emojiFor("+1")).toBe("👍");
    expect(emojiFor("tada")).toBe("🎉");
    expect(emojiFor("ocean")).toBe("🌊");
    expect(emojiFor("face_with_tears_of_joy")).toBe("😂");
    expect(emojiFor("JOY")).toBe("😂");
    expect(emojiFor("nope_not_a_thing")).toBeNull();
  });

  it("ranks an exact name, then prefixes, then inner words, then substrings", () => {
    const cat = searchEmoji("cat");
    expect(cat[0]).toEqual({ emoji: "🐱", name: "cat" });
    expect(cat.map((h) => h.emoji)).toContain("🐈");
    const fire = searchEmoji("fire").map((h) => h.emoji);
    expect(fire[0]).toBe("🔥");
    expect(fire).toContain("🚒");
    expect(searchEmoji("thumbs")[0]!.emoji).toBe("👍");
    expect(searchEmoji("")).toEqual([]);
    expect(searchEmoji("zzzzzz")).toEqual([]);
  });

  it("lists each emoji once, at most `limit` of them", () => {
    const hits = searchEmoji("heart", 5);
    expect(hits).toHaveLength(5);
    expect(new Set(hits.map((h) => h.emoji)).size).toBe(5);
  });

  it("sees a :name being typed only after two characters, at a word start", () => {
    expect(emojiQueryAt("hello :ca", 9)).toEqual({ start: 6, query: "ca" });
    expect(emojiQueryAt(":ca", 3)).toEqual({ start: 0, query: "ca" });
    expect(emojiQueryAt("(:ca", 4)).toEqual({ start: 1, query: "ca" });
    expect(emojiQueryAt("hello :c", 8)).toBeNull();
    expect(emojiQueryAt("at 10:30", 8)).toBeNull();
    expect(emojiQueryAt("http://x", 8)).toBeNull();
    // only what's before the caret counts
    expect(emojiQueryAt("hello :cat yes", 10)).toEqual({ start: 6, query: "cat" });
    expect(emojiQueryAt("hello :cat yes", 14)).toBeNull();
  });

  it("turns a finished :name: into its emoji, and leaves unknown ones alone", () => {
    expect(shortcodeAt("so :joy:", 8)).toEqual({ start: 3, end: 8, emoji: "😂" });
    expect(shortcodeAt(":+1:", 4)).toEqual({ start: 0, end: 4, emoji: "👍" });
    expect(shortcodeAt("at 10:30:", 9)).toBeNull();
    expect(shortcodeAt("so :nope_not_a_thing:", 21)).toBeNull();
    expect(shortcodeAt("so :joy: and", 12)).toBeNull();
  });
});
