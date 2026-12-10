// The mock's copy of rainshadow_proto::chantag must give the core's names (same vectors).
import { describe, expect, it } from "vitest";
import { base32, channelTag, displayNames, resolve, sha256, type Chan } from "./chantag";

const enc = (s: string) => new TextEncoder().encode(s);
const hex = (b: Uint8Array) => [...b].map((x) => x.toString(16).padStart(2, "0")).join("");

describe("chantag", () => {
  it("hashes and encodes like the core", () => {
    expect(hex(sha256(enc("abc")))).toBe("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    expect(hex(sha256(enc("a".repeat(100))))).toBe("2816597888e4a0d3a36b82b83316ab32680eb8f00f8cd3b904d681246d285a0e");
    for (const [i, o] of [["", ""], ["f", "my"], ["fo", "mzxq"], ["foo", "mzxw6"], ["foob", "mzxw6yq"], ["fooba", "mzxw6ytb"], ["foobar", "mzxw6ytboi"]]) {
      expect(base32(enc(i!))).toBe(o);
    }
  });

  it("derives the same tags as rainshadow_proto", () => {
    expect(channelTag("00".repeat(16))).toBe("n7edv4pgjcdmgxnpell7hz7yjmweorkyqpm35ls5yfbx2ukir4fq");
    const seq = [...Array(16).keys()].map((i) => i.toString(16).padStart(2, "0")).join("");
    expect(channelTag(seq)).toBe("y7spaqhr4bzxhk6srf4j55pel6qz7isbyh332nzdktgctj7hgpqa");
  });

  const A = "abcdefghij2222222222222222222222222222222222222222aa";
  const B = "abcdefgxyz2222222222222222222222222222222222222222aa";
  const C = "zzzzzzzzzz2222222222222222222222222222222222222222aa";

  it("extends only colliding tags", () => {
    const chans: Chan[] = [
      { name: "#c", tag: A },
      { name: "#c", tag: B },
      { name: "#c", tag: C },
      { name: "#d", tag: A },
      { name: "#c", tag: null },
    ];
    expect(displayNames(chans)).toEqual(["#c~abcdefgh", "#c~abcdefgx", "#c~zzzzzz", "#d~abcdef", "#c"]);
  });

  it("resolves typed names", () => {
    const chans: Chan[] = [
      { name: "#c", tag: A },
      { name: "#c", tag: B },
      { name: "#solo", tag: C },
      { name: "#open", tag: null },
      { name: "#open", tag: A },
    ];
    expect(resolve("#solo", chans)).toEqual({ kind: "one", index: 2 });
    expect(resolve("#open", chans)).toEqual({ kind: "one", index: 3 });
    expect(resolve("#c", chans)).toEqual({ kind: "ambiguous", indices: [0, 1] });
    expect(resolve("#c~abcdefgh", chans)).toEqual({ kind: "one", index: 0 });
    expect(resolve("#c~abcdef", chans)).toEqual({ kind: "ambiguous", indices: [0, 1] });
    expect(resolve("#open~abcdef", chans)).toEqual({ kind: "one", index: 4 });
    expect(resolve("#none", chans)).toEqual({ kind: "none" });
    expect(resolve("#c~abc", chans).kind).toBe("invalid");
    expect(resolve("#c~abcdef1", chans).kind).toBe("invalid");
  });
});
