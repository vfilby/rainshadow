// Same fixture and expectations as the TUI's palette tests (crates/rainshadow-tui/src/palette.rs),
// so ⌘K and Ctrl-K list and rank the same things.
import { describe, expect, it } from "vitest";
import type { BufferDto, BufferRef } from "./api";
import { CATALOG, paletteItems, scopeOf, type Sources } from "./palette";

const n = "01".repeat(16);
const buf = (id: BufferRef, title: string, unread = 0, mentions = 0) => ({
  dto: { id, title, topic: null, unread, closed: false, mentions, last_activity_ms: 0 } as BufferDto,
  mentions,
  netName: id.kind === "status" ? "" : "corvidae",
});

function src(): Sources {
  return {
    buffers: [
      buf({ kind: "status" }, "status"),
      buf({ kind: "network", network: n }, "corvidae"),
      buf({ kind: "channel", network: n, id: "0a".repeat(16) }, "#general", 3),
      buf({ kind: "channel", network: n, id: "0b".repeat(16) }, "#lore"),
      buf({ kind: "query", network: n, peer: "02".repeat(16) }, "muninn", 1, 1),
    ],
    people: ["muninn", "corvus", "lenore"].map((nick) => ({ network: n, netName: "corvidae", nick })),
    listed: ["#general", "#lore", "#rooftop"].map((name) => ({ network: n, netName: "corvidae", name, topic: "", joined: name !== "#rooftop" })),
    actions: [],
  };
}
const labels = (q: string) => paletteItems(src(), q).map((i) => i.label);

describe("palette", () => {
  it("scopes", () => {
    expect(scopeOf("/net")).toEqual(["commands", "net"]);
    expect(scopeOf("@mun")).toEqual(["people", "mun"]);
    expect(scopeOf("#gen")).toEqual(["channels", "#gen"]);
    expect(scopeOf("gen")).toEqual(["all", "gen"]);
  });

  it("lists buffers by attention when nothing is typed", () => {
    expect(labels("")).toEqual(["muninn", "#general", "status", "corvidae", "#lore"]);
  });

  it("ranks and scopes like the TUI", () => {
    expect(labels("gen")[0]).toBe("#general");
    expect(labels("#")).toEqual(["#general", "#lore", "#rooftop"]);
    expect(paletteItems(src(), "roof")[0]!.target).toEqual({ kind: "join", network: n, name: "#rooftop" });
    expect(labels("@")).toEqual(["muninn", "corvus", "lenore"]);
    expect(labels("@cor")).toEqual(["corvus"]);
    const inv = paletteItems(src(), "/net inv")[0]!;
    expect(inv.label).toBe("/network invite");
    expect(inv.target).toEqual({ kind: "command", line: "/network invite", run: true });
    expect(paletteItems(src(), "/join")[0]!.target).toEqual({ kind: "command", line: "/join ", run: false });
    expect(labels("le")).toContain("lenore");
    expect(labels("l").slice(0, 2)).toEqual(["#lore", "lenore"]);
  });

  it("has the shared catalog", () => {
    expect(CATALOG.length).toBeGreaterThan(20);
    expect(CATALOG.find((c) => c.name === "network invite")?.args).toBe("none");
  });
});
