import { describe, expect, it } from "vitest";
import { qr, QUIET } from "./qr";

const LINK =
  "rainshadow://rain.example.org/device?v=4&tls=1&s=ncf6wYThraNp3Hvw6g3zECqKhSQwhfk-zBzUoVwStal&fp=TmUAlDh1NMWtbQSxQ7rctC&m=AAECAwQFBgcICQoLDA0ODw";

/** Paint the path back into a grid of modules. */
function grid(q: { size: number; path: string }): boolean[][] {
  const g = Array.from({ length: q.size }, () => Array<boolean>(q.size).fill(false));
  for (const m of q.path.matchAll(/M(\d+) (\d+)h(\d+)v1h-(\d+)z/g)) {
    const [x, y, w] = [Number(m[1]), Number(m[2]), Number(m[3])];
    expect(m[4]).toBe(m[3]);
    for (let i = 0; i < w; i++) {
      expect(g[y]![x + i]).toBe(false); // runs never overlap
      g[y]![x + i] = true;
    }
  }
  return g;
}

describe("qr", () => {
  it("draws a device link as a square code with a quiet zone and three finder patterns", () => {
    const q = qr(LINK);
    const n = q.size - 2 * QUIET;
    expect((n - 17) % 4).toBe(0); // a real QR version: 21, 25, 29, …
    expect(n).toBeGreaterThanOrEqual(41); // ~150 bytes at level M needs version 6 or more
    expect(n).toBeLessThanOrEqual(57); // and stays coarse enough to scan off a screen
    const g = grid(q);
    // the whole path is made of the runs we parsed
    expect(q.path.replace(/M\d+ \d+h\d+v1h-\d+z/g, "")).toBe("");
    // quiet zone: nothing dark in the margin
    for (let i = 0; i < q.size; i++) {
      for (let k = 0; k < QUIET; k++) {
        expect(g[k]![i] || g[q.size - 1 - k]![i] || g[i]![k] || g[i]![q.size - 1 - k]).toBe(false);
      }
    }
    // finder patterns (7×7: dark ring, light ring, dark 3×3 centre) in three corners
    const finder = (r0: number, c0: number) => {
      for (let r = 0; r < 7; r++) {
        for (let c = 0; c < 7; c++) {
          const ring = Math.max(Math.abs(r - 3), Math.abs(c - 3));
          expect(g[r0 + r]![c0 + c], `finder ${r0},${c0} at ${r},${c}`).toBe(ring !== 2);
        }
      }
    };
    finder(QUIET, QUIET);
    finder(QUIET, QUIET + n - 7);
    finder(QUIET + n - 7, QUIET);
  });

  it("is the same code for the same text, a different one for another", () => {
    expect(qr(LINK).path).toBe(qr(LINK).path);
    expect(qr(LINK + "x").path).not.toBe(qr(LINK).path);
  });
});
