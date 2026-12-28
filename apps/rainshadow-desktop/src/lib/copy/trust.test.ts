// The trust copy is a set of security claims about one protocol version. These tests fail
// when the protocol (rainshadow-proto) or the sections it paraphrases (SPEC §13, §13.1) change,
// so someone re-reads every sentence in trust.ts before the bump ships. To pass again:
// review trust.ts against the new SPEC, then update the constants or the hash below.

import { describe, expect, it } from "vitest";
import protoLib from "../../../../../crates/rainshadow-proto/src/lib.rs?raw";
import spec from "../../../../../SPEC.md?raw";
import { sha256 } from "../chantag";
import * as trust from "./trust";

const hex = (b: Uint8Array) => [...b].map((x) => x.toString(16).padStart(2, "0")).join("");

/** SPEC §13 and §13.1, whitespace-normalized. */
function section13(): string {
  const start = spec.indexOf("## 13. What the server learns");
  const end = spec.indexOf("## 14.", start);
  expect(start).toBeGreaterThan(0);
  return spec.slice(start, end).replace(/\s+/g, " ").trim();
}

describe("trust copy is keyed to the protocol", () => {
  it("matches CLIENT_PROTOCOL", () => {
    const m = /pub const CLIENT_PROTOCOL: u32 = (\d+);/.exec(protoLib);
    expect(m, "CLIENT_PROTOCOL not found in rainshadow-proto").not.toBeNull();
    expect(Number(m![1]), "protocol bumped: review src/lib/copy/trust.ts, then update COPY_CLIENT_PROTOCOL").toBe(
      trust.COPY_CLIENT_PROTOCOL,
    );
  });

  it("matches the server API version", () => {
    const m = /pub const PROTOCOL_VERSION: &str = "([^"]+)";/.exec(protoLib);
    expect(m).not.toBeNull();
    expect(m![1], "server API bumped: review src/lib/copy/trust.ts, then update COPY_SERVER_API").toBe(trust.COPY_SERVER_API);
  });

  it("was reviewed against this text of SPEC §13", () => {
    const h = hex(sha256(new TextEncoder().encode(section13()))).slice(0, 16);
    expect(h, "SPEC §13 changed: review src/lib/copy/trust.ts, then update this hash").toBe("84b9b124caf99a8c");
  });
});

describe("trust copy wording", () => {
  const all = JSON.stringify(trust) + Object.values(trust).filter((v) => typeof v === "function").map(String).join("\n");

  it("never says verified, trusted, online or delivered", () => {
    expect(all).not.toMatch(/\bverified\b|\btrusted\b|\bonline\b|\bdelivered\b/i);
  });

  it("formats retention from the server TTL", () => {
    expect(trust.retention(14 * 86_400)).toBe("14 days");
    expect(trust.retention(86_400)).toBe("1 day");
    expect(trust.retention(7200)).toBe("2 hours");
    expect(trust.retention(null)).toBe("14 days");
  });

  it("states the leaks", () => {
    const can = trust.serverCanSee("jpod").map((c) => c.lead + c.rest).join(" ");
    expect(can).toMatch(/who shares a group with whom/);
    expect(can).toMatch(/who uploaded, who downloaded/);
    expect(can).toMatch(/changed their picture/);
    const infer = trust.networkInfers("jpod").map((c) => c.lead + c.rest).join(" ");
    expect(infer).toMatch(/invitation/);
  });

  it("matrix never relies on dots alone", () => {
    for (const kind of ["open", "invite", "secret", "direct"] as const) {
      for (const row of trust.whoSeesWhat({ kind, network: "n", server: "s", members: ["a"], others: [] }))
        for (const c of row.cells) expect(c.text.length).toBeGreaterThan(1);
    }
  });
});
