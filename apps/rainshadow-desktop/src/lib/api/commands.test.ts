// The mock's slash parser (used in a plain browser and in Playwright) must agree with the
// real one (rainshadow-commands, used by the TUI and, through the bridge, the app). The
// fixture is generated from Rust: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop fixture.
import { describe, expect, it } from "vitest";
import fixture from "./commands.fixture.json";
import { parseMock } from "./mock";

type Case = { input: string; ok?: unknown; error?: "usage" | "empty" };

describe("parseMock matches rainshadow-commands", () => {
  for (const c of fixture as Case[]) {
    it(JSON.stringify(c.input), () => {
      if (c.error) {
        let kind: string | null = null;
        try {
          parseMock(c.input);
        } catch (e) {
          kind = (e as { kind?: string }).kind ?? "thrown";
        }
        expect(kind).toBe(c.error);
      } else {
        expect(parseMock(c.input)).toEqual(c.ok);
      }
    });
  }
});
