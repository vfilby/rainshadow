import { describe, expect, it } from "vitest";
import { fpGroups, madeAt, nickProblem, readLink, waitedFor } from "./flows";

const JOIN = "rainshadow://rain.example.org/join?v=3&tls=1&s=ncf6wYThraNp3Hvw6g3zECqKhSQwhfk-zBzUoVwStal&fp=TmUAlDh1NMWtbQSxQ7rctC";
const DEVICE = "rainshadow://rain.example.org/device?v=3&tls=1&s=ncf6wYThraNp3Hvw6g3zECqKhSQwhfk-zBzUoVwStal&fp=TmUAlDh1NMWtbQSxQ7rctC&m=0ChcG_t-jv-AKfS24Ez_iQ";
const CREATE = "rainshadow://rain.example.org/create?v=3&tls=1&t=abcDEF123";

describe("readLink", () => {
  it("tells invites from creation links", () => {
    const j = readLink(JOIN);
    expect(j.kind).toBe("join");
    expect(j.host).toBe("rain.example.org");
    expect(j.problem).toBeNull();
    expect(fpGroups(j.fingerprint)).toHaveLength(8);
    const c = readLink(CREATE);
    expect(c.kind).toBe("create");
    expect(c.problem).toBeNull();
    const d = readLink(DEVICE);
    expect(d.kind).toBe("device");
    expect(d.host).toBe("rain.example.org");
    expect(d.problem).toBeNull();
    expect(fpGroups(d.fingerprint)).toHaveLength(8);
    expect(readLink(DEVICE.replace(/&m=.*/, "")).problem).toMatch(/cut short/);
  });

  it("cleans terminal copies", () => {
    const boxed = `│ ${JOIN.slice(0, 40)} │\n│ ${JOIN.slice(40)} │`;
    expect(readLink(boxed).link).toBe(JOIN);
  });

  it("explains what's wrong", () => {
    expect(readLink("").problem).toBeNull();
    expect(readLink("hello").problem).toMatch(/isn't a rainshadow link/);
    expect(readLink(JOIN.slice(0, 50)).problem).toMatch(/cut short/);
    expect(readLink(JOIN.replace("v=3", "v=2")).problem).toMatch(/different version/);
    expect(readLink("rainshadow://x/what?").problem).toMatch(/can't tell/);
  });
});

describe("helpers", () => {
  it("waits in minutes, never seconds", () => {
    expect(waitedFor(5_000)).toBe("under a minute");
    expect(waitedFor(125_000)).toBe("2 min");
    expect(waitedFor(65 * 60_000)).toBe("1 h 5 min");
    expect(waitedFor(120 * 60_000)).toBe("2 h");
  });

  it("dates invites in words", () => {
    const now = new Date(2026, 11, 9, 21, 30).getTime();
    expect(madeAt(new Date(2026, 11, 9, 21, 0).getTime(), now)).toBe("today, 21:00");
    expect(madeAt(new Date(2026, 11, 8, 8, 12).getTime(), now)).toBe("yesterday, 08:12");
    expect(madeAt(new Date(2026, 11, 2, 9, 31).getTime(), now)).toBe("2 Dec, 09:31");
  });

  it("checks nicks", () => {
    expect(nickProblem(" ")).toMatch(/Pick/);
    expect(nickProblem("a b")).toMatch(/spaces/);
    expect(nickProblem("blackberry")).toBeNull();
  });
});
