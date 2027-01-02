// My own sidebar layout (SPEC §8.10): sections, channel and network order, against `vite` +
// MockBackend. Private to me; the mock keeps it like the core does.
import { expect, test, type Page } from "@playwright/test";

async function shell(page: Page) {
  await page.goto(`/?fresh&botdelay=60`);
  await expect(page.getByTestId("shell")).toBeVisible();
}

/** Titles of a network's channel rows and section dividers, top to bottom. */
const rows = (page: Page, net: string) =>
  page
    .getByRole("region", { name: `Network ${net}` })
    .locator('[data-testid^="buf-#"], [data-testid^="group-"]')
    .evaluateAll((els) => els.map((e) => (e.getAttribute("data-testid") ?? "").replace(/^buf-|^group-[^-]+-/, "")));

test.describe("arranging my sidebar", () => {
  test("a section from the channel menu, then drag a channel into it @webkit", async ({ page }) => {
    await shell(page);
    const general = page.locator('[data-testid="buf-#general"]').first();
    await general.click({ button: "right" });
    await page.getByTestId("chan-menu-#general").getByRole("menuitem", { name: "New section…" }).click();
    const composer = page.getByTestId("composer");
    await expect(composer).toHaveValue("/section ");
    await composer.pressSequentially("Favourites");
    await composer.press("Enter");
    await expect(page.getByTestId("group-jpod-Favourites")).toBeVisible();
    const r = await rows(page, "jpod");
    expect(r.indexOf("Favourites")).toBe(r.indexOf("#general") - 1);

    // Drag #shallows (in the shared group Projects) onto the top half of #general: it lands
    // above it, in Favourites.
    const shallows = page.locator('[data-testid="buf-#shallows"]').first();
    await shallows.dragTo(general, { targetPosition: { x: 20, y: 3 } });
    const fav = async () => {
      const r = await rows(page, "jpod");
      return r.slice(r.indexOf("Favourites"), r.indexOf("Favourites") + 3);
    };
    await expect.poll(fav).toEqual(["Favourites", "#shallows", "#general"]);
  });

  test("drag a network band; ⌥⌘↓ moves the channel you're in", async ({ page }) => {
    await shell(page);
    const bands = () => page.locator('section.net').evaluateAll((els) => els.map((e) => e.getAttribute("aria-label")));
    expect((await bands())[0]).toBe("Network jpod");
    await page.getByTestId("net-lpod").dragTo(page.getByTestId("net-jpod"), { targetPosition: { x: 20, y: 2 } });
    await expect.poll(bands).toEqual(["Network lpod", "Network jpod"]);

    await page.locator('[data-testid="buf-#general"]').first().click();
    const before = await rows(page, "jpod");
    const i = before.indexOf("#general");
    await page.keyboard.press("ControlOrMeta+Alt+ArrowDown");
    await expect.poll(async () => (await rows(page, "jpod")).indexOf("#general")).toBeGreaterThan(i);
  });

  test("rename a section from its menu; reset goes back to the shared groups", async ({ page }) => {
    await shell(page);
    const before = await rows(page, "jpod");
    await page.getByTestId("group-jpod-Projects").click({ button: "right" });
    await page.getByTestId("section-menu-jpod-Projects").getByRole("menuitem", { name: "Rename section…" }).click();
    const composer = page.getByTestId("composer");
    await expect(composer).toHaveValue("/section rename ");
    await composer.pressSequentially("Builds");
    await composer.press("Enter");
    await expect(page.getByTestId("group-jpod-Builds")).toBeVisible();
    await expect(page.getByTestId("group-jpod-Projects")).toHaveCount(0);

    await page.getByTestId("net-jpod").hover();
    await page.getByRole("button", { name: "More for jpod" }).click();
    await page.getByRole("menuitem", { name: "Reset my sections" }).click();
    await expect.poll(() => rows(page, "jpod")).toEqual(before);
  });
});
