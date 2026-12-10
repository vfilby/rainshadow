// Same fixture and expectations as the TUI's palette tests (crates/rainshadow-tui/src/palette.rs),
// so ⌘K and Ctrl-K list and rank the same things.
import { describe, expect, it } from "vitest";
import type { BufferDto, BufferRef } from "./api";
import { CATALOG, paletteItems, scopeOf, type Sources } from "./palette";

const n = "01".repeat(16);
const buf = (id: BufferRef, title: string, unread = 0, mentions = 0) => ({
  dto: { id, title, topic: null, unread, closed: false, mentions, last_activity_ms: 0 } as BufferDto,
  mentions,
  netName: id.kind === "status" ? "" : "jpod",
});

function src(): Sources {
  return {
    buffers: [
      buf({ kind: "status" }, "status"),
      buf({ kind: "network", network: n }, "jpod"),
      buf({ kind: "channel", network: n, id: "0a".repeat(16) }, "#general", 3),
      buf({ kind: "channel", network: n, id: "0b".repeat(16) }, "#songs"),
      buf({ kind: "query", network: n, peer: "02".repeat(16) }, "blackberry", 1, 1),
    ],
    people: ["blackberry", "ruffles", "scarlet"].map((nick) => ({ network: n, netName: "jpod", nick })),
    listed: ["#general", "#songs", "#rooftop"].map((name) => ({ network: n, netName: "jpod", name, topic: "", joined: name !== "#rooftop" })),
    actions: [],
  };
}
const labels = (q: string) => paletteItems(src(), q).map((i) => i.label);

describe("palette", () => {
  it("scopes", () => {
    expect(scopeOf("/net")).toEqual(["commands", "net"]);
    expect(scopeOf("@bla")).toEqual(["people", "bla"]);
    expect(scopeOf("#gen")).toEqual(["channels", "#gen"]);
    expect(scopeOf("gen")).toEqual(["all", "gen"]);
  });

  it("lists buffers by attention when nothing is typed", () => {
    expect(labels("")).toEqual(["blackberry", "#general", "status", "jpod", "#songs"]);
  });

  it("ranks and scopes like the TUI", () => {
    expect(labels("gen")[0]).toBe("#general");
    expect(labels("#")).toEqual(["#general", "#songs", "#rooftop"]);
    expect(paletteItems(src(), "roof")[0]!.target).toEqual({ kind: "join", network: n, name: "#rooftop" });
    expect(labels("@")).toEqual(["blackberry", "ruffles", "scarlet"]);
    expect(labels("@ruf")).toEqual(["ruffles"]);
    const inv = paletteItems(src(), "/net inv")[0]!;
    expect(inv.label).toBe("/network invite");
    expect(inv.target).toEqual({ kind: "command", line: "/network invite", run: true });
    expect(paletteItems(src(), "/join")[0]!.target).toEqual({ kind: "command", line: "/join ", run: false });
    expect(labels("le")).toContain("scarlet");
    expect(labels("r").slice(0, 2)).toEqual(["#rooftop", "ruffles"]);
  });

  it("has the shared catalog", () => {
    expect(CATALOG.length).toBeGreaterThan(20);
    expect(CATALOG.find((c) => c.name === "network invite")?.args).toBe("none");
  });
});
