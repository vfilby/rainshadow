// Shared files beyond images: the PDF page preview and viewer, the audio player (bytes only
// on play), Open, and s / o in select mode. MockBackend seeds #shallows with a real three-page
// PDF and a one-second WAV.
import { expect, test, type Page } from "@playwright/test";

type Mock = { fetches: Record<string, number>; saved: string[]; opened: string[] };

async function shallows(page: Page) {
  await page.goto("/?fresh");
  await expect(page.getByTestId("shell")).toBeVisible();
  await page.getByTestId("buf-#shallows").click();
  await expect(page.getByTestId("buffer-title")).toContainText("#shallows");
}

const fetches = (page: Page) =>
  page.evaluate(() => ({ ...(globalThis as unknown as { __rainshadowMock: Mock }).__rainshadowMock.fetches }));

test.describe("files", () => {
  test("PDF: first page on the card, then a viewer that pages with ← → @webkit", async ({ page }) => {
    await shallows(page);
    const thumb = page.getByTestId("file-pdf");
    await expect(thumb).toBeVisible();
    await expect(page.getByTestId("file-pages")).toHaveText("3 pages");
    // the thumbnail is drawn (not a blank canvas)
    await expect
      .poll(() => thumb.locator("canvas").evaluate((c: HTMLCanvasElement) => c.width > 0 && c.toDataURL().length > 2000))
      .toBe(true);
    await thumb.click();
    const viewer = page.getByTestId("pdf-viewer");
    await expect(viewer).toBeFocused();
    await expect(page.getByTestId("pdf-count")).toHaveText("page 1 of 3");
    await expect(page.getByTestId("pdf-prev")).toBeDisabled();
    await page.keyboard.press("ArrowRight");
    await expect(page.getByTestId("pdf-count")).toHaveText("page 2 of 3");
    await page.keyboard.press("End");
    await expect(page.getByTestId("pdf-count")).toHaveText("page 3 of 3");
    await expect(page.getByTestId("pdf-next")).toBeDisabled();
    await page.keyboard.press("ArrowLeft");
    await expect(page.getByTestId("pdf-count")).toHaveText("page 2 of 3");
    await page.keyboard.press("Escape");
    await expect(viewer).toHaveCount(0);
    await expect(thumb).toBeFocused();
  });

  test("audio: bytes load only when play is pressed @webkit", async ({ page }) => {
    await shallows(page);
    const play = page.getByTestId("file-play");
    await expect(play).toBeVisible();
    await expect(page.getByTestId("file-scrub")).toBeDisabled();
    await page.waitForTimeout(300);
    const wavId = await page.evaluate(() => {
      const m = (globalThis as unknown as { __rainshadowMock: { lines: Map<string, Array<{ id: string; file: { media: string } | null }>> } }).__rainshadowMock;
      for (const ls of m.lines.values()) for (const l of ls) if (l.file?.media === "audio") return l.id;
      return null;
    });
    expect(wavId).not.toBeNull();
    expect((await fetches(page))[wavId!]).toBeUndefined();
    await expect(page.getByTestId("file-audio")).toHaveCount(0);
    await play.click();
    await expect(page.getByTestId("file-audio")).toHaveAttribute("src", /^blob:/);
    expect((await fetches(page))[wavId!]).toBe(1);
    await expect(page.getByTestId("file-scrub")).toBeEnabled();
    await expect(page.getByTestId("file-time")).toContainText("/ 0:01");
  });

  test("Open saves to Downloads, then opens that copy", async ({ page }) => {
    await shallows(page);
    const card = page.getByTestId("file").filter({ hasText: "kelp-survey.pdf" });
    await card.getByTestId("file-open").click();
    await expect(card.getByTestId("file-reveal")).toBeVisible();
    const m = await page.evaluate(() => {
      const x = (globalThis as unknown as { __rainshadowMock: Mock }).__rainshadowMock;
      return { saved: [...x.saved], opened: [...x.opened] };
    });
    expect(m).toEqual({ saved: ["/Users/mock/Downloads/kelp-survey.pdf"], opened: ["/Users/mock/Downloads/kelp-survey.pdf"] });
  });

  test("select mode: s saves and o opens the selected line's file; shown only on file lines", async ({ page }) => {
    await shallows(page);
    const composer = page.getByTestId("composer");
    await composer.focus();
    await composer.press("Alt+ArrowUp"); // the last line: the audio note
    const mode = page.getByTestId("select-mode");
    await expect(mode).toContainText("s save");
    await expect(mode).toContainText("o open");
    await page.keyboard.press("s");
    await expect(page.getByTestId("toast")).toContainText("saved to ~/Downloads/pod-call.wav");
    await page.keyboard.press("o");
    await expect.poll(() => page.evaluate(() => [...(globalThis as unknown as { __rainshadowMock: Mock }).__rainshadowMock.opened])).toEqual([
      "/Users/mock/Downloads/pod-call.wav",
    ]);
    // the PDF line, then a line without a file: no s / o
    await page.keyboard.press("ArrowUp");
    await expect(mode).toContainText("s save");
    await page.keyboard.press("ArrowUp");
    await expect(mode).not.toContainText("s save");
    await page.keyboard.press("s");
    expect(await page.evaluate(() => (globalThis as unknown as { __rainshadowMock: Mock }).__rainshadowMock.saved.length)).toBe(1);
  });

  test("anything but documents, pictures, audio and video is saved and shown, never opened", async ({ page }) => {
    await shallows(page);
    await page.evaluate(async () => {
      const m = (globalThis as unknown as { __rainshadowMock: { buffers(): Promise<Array<{ title: string; id: unknown }>>; sendFile(b: unknown, n: string, x: Uint8Array, c: string, r: null): Promise<string> } }).__rainshadowMock;
      const shallows = (await m.buffers()).find((b) => b.title === "#shallows")!.id;
      await m.sendFile(shallows, "install.command", new TextEncoder().encode("#!/bin/sh\n"), "", null);
    });
    const card = page.getByTestId("file").filter({ hasText: "install.command" });
    await expect(card.getByTestId("file-open")).toHaveCount(0);
    await expect(card.getByTestId("file-reveal")).toBeVisible();
    // o on its line: saved, not opened, and the toast says why
    await page.getByTestId("composer").press("Alt+ArrowUp");
    await expect(page.getByTestId("select-mode")).toContainText("o open");
    await page.keyboard.press("o");
    await expect(page.getByTestId("toast").filter({ hasText: "not opened" })).toBeVisible();
    const m = await page.evaluate(() => {
      const x = (globalThis as unknown as { __rainshadowMock: Mock }).__rainshadowMock;
      return { saved: [...x.saved], opened: [...x.opened] };
    });
    expect(m).toEqual({ saved: ["/Users/mock/Downloads/install.command"], opened: [] });
  });
});
