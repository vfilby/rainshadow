// The markdown port must agree with rainshadow-commands (the TUI's parser). The fixture is
// generated from Rust: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop fixture.
import { describe, expect, it } from "vitest";
import fuzzyCases from "./fuzzy.fixture.json";
import { fuzzyScore } from "./format";
import fixture from "./markdown.fixture.json";
import { mdPlain, parseMarkdown } from "./markdown";

describe("parseMarkdown matches rainshadow-commands", () => {
  for (const c of fixture) {
    it(JSON.stringify(c.input), () => {
      expect(parseMarkdown(c.input)).toEqual(c.blocks);
      expect(mdPlain(c.input)).toBe(c.plain);
    });
  }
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
