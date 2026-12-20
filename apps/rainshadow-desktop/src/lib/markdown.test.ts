// The markdown port must agree with rainshadow-commands (the TUI's parser). The fixture is
// generated from Rust: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop fixture.
import { describe, expect, it } from "vitest";
import fuzzyCases from "./fuzzy.fixture.json";
import { fuzzyScore } from "./format";
import fixture from "./markdown.fixture.json";
import { firstLink, mdPlain, parseMarkdown } from "./markdown";

describe("parseMarkdown matches rainshadow-commands", () => {
  for (const c of fixture) {
    it(JSON.stringify(c.input), () => {
      expect(parseMarkdown(c.input)).toEqual(c.blocks);
      expect(mdPlain(c.input)).toBe(c.plain);
    });
  }
});

describe("firstLink", () => {
  it("finds the first link, labelled or bare, outside code", () => {
    expect(firstLink("see [the run](https://a.b/r/1) and https://a.b/r/2")).toBe("https://a.b/r/1");
    expect(firstLink("ci failed: https://github.com/x/y/actions/runs/5.")).toBe("https://github.com/x/y/actions/runs/5");
    expect(firstLink("`https://a.b/in-code` then https://a.b/real")).toBe("https://a.b/real");
    expect(firstLink("```\nhttps://a.b/fenced\n```\nhttps://a.b/after")).toBe("https://a.b/after");
    expect(firstLink("no links here")).toBeNull();
  });
});

describe("bare URLs", () => {
  it("url_end_trailing_parens_is_linear", () => {
    // Mirrors the Rust test: a 4096-byte URL ending in a run of unbalanced `)`. Counting
    // parentheses once keeps this linear (the old port rescanned and allocated per strip).
    const u = "https://x.y/(" + "a".repeat(2047);
    const text = u + ")".repeat(4096 - u.length);
    expect(text.length).toBe(4096);
    const started = performance.now();
    const blocks = parseMarkdown(text);
    const took = performance.now() - started;
    expect(blocks).toEqual([
      { kind: "para", spans: [{ text: `${u})`, link: `${u})` }, { text: ")".repeat(4096 - u.length - 1) }] },
    ]);
    expect(took).toBeLessThan(20);
  });
});

describe("fuzzyScore matches rainshadow-commands", () => {
  for (const c of fuzzyCases) {
    it(`${c.query} ~ ${c.target}`, () => {
      const s = fuzzyScore(c.query, c.target);
      if (c.score === null) expect(s).toBeNull();
      else expect(s).toBeCloseTo(c.score, 9);
    });
  }
});
