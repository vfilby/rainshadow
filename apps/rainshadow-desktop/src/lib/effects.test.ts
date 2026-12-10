// The mock's receipt text matches the Rust catalog (effects.fixture.json, from the bridge).
import { describe, expect, it } from "vitest";
import { commandEffect } from "./effects";
import fixture from "./effects.fixture.json";

const vars = fixture.sample_vars as Array<[string, string]>;

describe("command effects (C19)", () => {
  it("fills every effect like rainshadow-commands, with and without arguments", () => {
    for (const e of fixture.effects) {
      expect(commandEffect(e.template.name, []), e.template.name).toEqual(e.empty);
      expect(commandEffect(e.template.name, vars), e.template.name).toEqual(e.sample);
    }
  });

  it("names with a slash or two words; unknown commands have none", () => {
    expect(commandEffect("/Network Kick", [])?.name).toBe("network kick");
    expect(commandEffect("me", [])).toBeNull();
  });
});
