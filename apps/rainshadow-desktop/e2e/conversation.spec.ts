// The conversation (REDESIGN §3, §4, §2.3): Letter and Log, runs, weather lines, seams, the
// unread line, mentions, thread hints, line actions and select mode, message states, the
// thread panel, and the composer (audience line, command receipt, Tab rule, combobox).
import { expect, test, type Page } from "@playwright/test";

const APP = "/?fresh&botdelay=60";

/** Open the app on a buffer (whatever launch shows first, e.g. Catch-up). */
async function open(page: Page, buffer = "#general", url = APP) {
  await page.goto(url);
  await expect(page.getByTestId("shell")).toBeVisible();
  await page.getByTestId(`buf-${buffer}`).click();
  // A secret channel's title draws a lock in place of `#`, then the name and tag.
  await expect(page.getByTestId("buffer-title")).toContainText(buffer.includes("~") ? buffer.slice(1) : buffer);
}

const composer = (page: Page) => page.getByTestId("composer");
const msgs = (page: Page) => page.getByTestId("messages");
const lines = (page: Page) => msgs(page).getByTestId("line");

async function send(page: Page, text: string) {
  await composer(page).fill(text);
  await composer(page).press("Enter");
}

test.describe("conversation", () => {
  test("Letter runs: one name per run; Log: one line each (⌘⇧D) @webkit", async ({ page }) => {
    await open(page);
    await expect(msgs(page)).toHaveAttribute("data-density", "letter");
    const first = lines(page).filter({ hasText: "morning, pod" });
    const second = lines(page).filter({ hasText: "if anything in your outbox" });
    await expect(first).toHaveAttribute("data-head", "true");
    await expect(second).toHaveAttribute("data-head", "false");
    // the continuation line has its time in the gutter, not a second name
    await expect(second.locator(".run-head")).toHaveCount(0);

    await page.keyboard.press("ControlOrMeta+Shift+KeyD");
    await expect(msgs(page)).toHaveAttribute("data-density", "log");
    await expect(second).toHaveAttribute("data-head", "true");
    await expect(second).toContainText("blackberry");
    // Log keeps notices one per line instead of folding them
    await expect(msgs(page).getByTestId("weather")).toHaveCount(0);
    await page.keyboard.press("ControlOrMeta+Shift+KeyD");
    await expect(msgs(page)).toHaveAttribute("data-density", "letter");
  });

  test("avatars: beside run heads and Log nicks, in Settings; /avatar opens the picker @webkit", async ({ page }) => {
    await open(page);
    const first = lines(page).filter({ hasText: "morning, pod" });
    const second = lines(page).filter({ hasText: "if anything in your outbox" });
    // blackberry has a picture in the mock; continuation lines have none of their own
    await expect(first.getByTestId("avatar")).toHaveAttribute("data-avatar", "picture");
    await expect(second.getByTestId("avatar")).toHaveCount(0);
    await expect(first.locator(".run-head .ts")).toHaveText(/^\d\d:\d\d$/);
    await page.keyboard.press("ControlOrMeta+Shift+KeyD");
    await expect(second.getByTestId("avatar")).toHaveCount(1);
    await page.keyboard.press("ControlOrMeta+Shift+KeyD");

    // mine is the default orca until I pick one in Settings
    await send(page, "orca check");
    const mine = lines(page).filter({ hasText: "orca check" });
    await expect(mine.getByTestId("avatar")).toHaveAttribute("data-avatar", "default");
    await page.getByTestId("open-settings").click();
    const settings = page.getByTestId("avatar-settings");
    await expect(settings).toContainText("Shown beside your nick on every network.");
    await expect(settings.getByTestId("avatar-remove")).toHaveCount(0);
    const png = await page.evaluate(async () => {
      const c = document.createElement("canvas");
      c.width = c.height = 8;
      c.getContext("2d")!.fillRect(0, 0, 8, 8);
      return c.toDataURL("image/png").split(",")[1]!;
    });
    const chooser = page.waitForEvent("filechooser");
    await settings.getByTestId("avatar-change").click();
    await (await chooser).setFiles({ name: "me.png", mimeType: "image/png", buffer: Buffer.from(png, "base64") });
    await expect(settings.getByTestId("avatar-remove")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(mine.getByTestId("avatar")).toHaveAttribute("data-avatar", "picture");

    // /avatar clear goes back to the orca; /avatar <path> opens the picker
    await send(page, "/avatar clear");
    await expect(mine.getByTestId("avatar")).toHaveAttribute("data-avatar", "default");
    const again = page.waitForEvent("filechooser");
    await send(page, "/avatar ~/me.png");
    await again;
  });

  test("weather line, start of history, unread line, mention, thread hint", async ({ page }) => {
    await open(page);
    await expect(msgs(page).getByTestId("start-of-history")).toContainText("The beginning of #general · open channel on jpod");
    await expect(msgs(page).getByTestId("weather").first()).toContainText("blackberry set the topic to “Salish Sea · be kind to the pod”");
    // my own join is the late joiner's origin card, not a guess about history
    await expect(msgs(page).getByTestId("seam").first()).toContainText("You joined #general here.");
    // the unread line is a sentence in alpenglow, never "new messages" in red
    // (a bot answers in #general while we're in #shallows)
    await page.getByTestId("buf-#shallows").click();
    await send(page, "/msg #general the relay is back.");
    await expect(page.getByTestId("buf-#general")).toContainText(/1|•/, { timeout: 5_000 }).catch(() => {});
    await page.waitForTimeout(400);
    await page.getByTestId("buf-#general").click();
    await expect(msgs(page).getByTestId("new-divider")).toHaveText(/^\s*\d+ new( since you stepped away at \d\d:\d\d)?\s*$/);
    // a mention marks the word, and says so to screen readers
    const m = lines(page).filter({ hasText: "GroupInfo republish path" });
    await expect(m.locator("mark.md-mention")).toHaveText("tahlequah");
    await expect(m.locator(".sr-only")).toHaveText("mentions you.");
    // the thread hint names who replied
    const root = lines(page).filter({ hasText: "stale join slot" });
    await expect(root.getByTestId("thread-link")).toContainText(/\d+ replies\s*· ruffles, granny(, blackberry)? · last \d\d:\d\d/);
  });

  test("seams: membership changes in a channel are boundaries, with consequences", async ({ page }) => {
    await open(page, "#offshore~n7edv4");
    const origin = msgs(page).locator('[data-testid="seam"][data-action="created"]');
    await expect(origin).toContainText("You made #offshore~n7edv4 here.");
    await expect(origin).toContainText("The tag ~n7edv4 comes from the channel itself");
    const added = msgs(page).locator('[data-testid="seam"][data-action="added"]');
    await expect(added).toContainText("+ granny");
    await expect(added).toContainText("blackberry added granny.");
    await expect(added).toContainText("granny sees what's said after this line. Earlier messages stay with the people who were here for them.");
  });

  test("reactions name people; the action toolbar uses words", async ({ page }) => {
    await open(page);
    const l = lines(page).filter({ hasText: "morning, pod" });
    const chip = l.getByTestId("reaction");
    await expect(chip).toHaveText(/🌊\s*ruffles, granny/);
    await expect(chip).toHaveAttribute("aria-label", "🌊 from ruffles and granny");
    await l.hover();
    const bar = l.getByTestId("line-actions");
    await expect(bar.getByRole("button", { name: "Reply" })).toBeVisible();
    await expect(bar.getByRole("button", { name: "React" })).toBeVisible();
    await expect(bar.getByRole("button", { name: "Mark unread" })).toBeVisible();
    await bar.getByTestId("act-more").click();
    await expect(l.getByTestId("act-copy-id")).toContainText(/Copy id #[0-9a-f]{6}/);
  });

  test("the reaction picker: arrows move, Esc gives focus back to React", async ({ page }) => {
    await open(page);
    const l = lines(page).filter({ hasText: "mailboxes rotate" });
    await l.hover();
    await l.getByTestId("act-react").click();
    const picker = page.getByTestId("reaction-picker");
    await expect(picker.getByRole("button", { name: "React thumbs up" })).toBeFocused();
    await page.keyboard.press("ArrowRight");
    await expect(picker.getByRole("button", { name: "React wave" })).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(picker).toBeHidden();
    await expect(l.getByTestId("act-react")).toBeFocused();
  });

  test("the reaction picker's other field suggests emoji by name; ↩ takes the first", async ({ page }) => {
    await open(page);
    const l = lines(page).filter({ hasText: "mailboxes rotate" });
    await l.hover();
    await l.getByTestId("act-react").click();
    const picker = page.getByTestId("reaction-picker");
    const field = picker.getByRole("textbox", { name: /Other reaction/ });
    await field.fill("sha");
    const suggest = picker.getByTestId("reaction-suggest");
    await expect(suggest.getByRole("button").first()).toHaveAccessibleName("React shark");
    // ↓ walks into the suggestions, ←/→ along them, ↑ back to the field
    await field.press("ArrowDown");
    await expect(suggest.getByRole("button").first()).toBeFocused();
    await page.keyboard.press("ArrowRight");
    await expect(suggest.getByRole("button").nth(1)).toBeFocused();
    await page.keyboard.press("ArrowUp");
    await expect(field).toBeFocused();
    await field.press("Enter");
    await expect(picker).toBeHidden();
    await expect(l.getByTestId("reaction").filter({ hasText: "🦈" })).toHaveCount(1);
    // an emoji typed as is goes through unchanged
    await l.hover();
    await l.getByTestId("act-react").click();
    await picker.getByRole("textbox", { name: /Other reaction/ }).fill("🐙");
    await expect(picker.getByTestId("reaction-suggest")).toHaveCount(0);
    await picker.getByRole("textbox", { name: /Other reaction/ }).press("Enter");
    await expect(l.getByTestId("reaction").filter({ hasText: "🐙" })).toHaveCount(1);
  });

  test("select mode: ⌥↑ selects, ↑↓ move, letters act, Esc returns to the composer", async ({ page }) => {
    await open(page);
    await composer(page).click();
    await composer(page).press("Alt+ArrowUp");
    const newest = lines(page).filter({ hasText: "mailboxes rotate" });
    await expect(newest).toBeFocused();
    await expect(page.getByTestId("select-mode")).toContainText("ruffles");
    // the list is one tab stop: only the selected line is in the tab order
    await expect(msgs(page).locator('[data-testid="line"][tabindex="0"]')).toHaveCount(1);
    await page.keyboard.press("ArrowUp");
    const mention = lines(page).filter({ hasText: "GroupInfo" });
    await expect(mention).toBeFocused();
    await expect(page.getByTestId("select-mode")).toContainText("blackberry");
    // edit applies to my lines only: dimmed here
    const off = page.getByTestId("select-mode").locator(".key.off");
    await expect(off).toHaveCount(1);
    await expect(off).toContainText("edit");
    // u marks unread from here
    await page.keyboard.press("u");
    await expect(page.getByTestId("toast").filter({ hasText: "marked unread from here" })).toBeVisible();
    // t opens the thread of a root, keeping the selection
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowUp");
    const root = lines(page).filter({ hasText: "stale join slot" });
    await expect(root).toBeFocused();
    await page.keyboard.press("t");
    await expect(page.getByTestId("thread-panel")).toBeVisible();
    await expect(root).toBeFocused();
    // + opens the picker on the selected line
    await page.keyboard.press("+");
    await expect(root.getByTestId("reaction-picker")).toBeVisible();
    await page.keyboard.press("Escape");
    // Esc leaves select mode for the composer
    await page.keyboard.press("Escape");
    await expect(composer(page)).toBeFocused();
    await expect(page.getByTestId("select-mode")).toHaveCount(0);
  });

  test("r replies in the thread: the thread composer takes focus", async ({ page }) => {
    await open(page);
    await composer(page).press("Alt+ArrowUp");
    await page.keyboard.press("r");
    await expect(page.getByTestId("thread-panel")).toBeVisible();
    await expect(page.getByTestId("thread-composer")).toBeFocused();
    await expect(page.getByTestId("thread-panel").getByTestId("thread-root")).toContainText("mailboxes rotate");
  });

  test("thread panel: root once, replies in runs, follow toggle, composer copy", async ({ page }) => {
    await open(page);
    await lines(page).filter({ hasText: "stale join slot" }).getByTestId("thread-link").click();
    const panel = page.getByTestId("thread-panel");
    await expect(panel.getByRole("heading")).toHaveText("Thread in #general");
    await expect(panel).toContainText(/blackberry's question · \d+ replies from ruffles, granny/);
    await expect(panel.getByTestId("thread-root")).toContainText("has anyone seen a stale join slot");
    // granny's two replies are one run
    const granny = panel.getByTestId("line").filter({ hasText: "trace from the second device" });
    await expect(granny).toHaveAttribute("data-head", "false");
    // the file says how long the server keeps it (trust P10)
    await expect(panel.getByTestId("file-expiry")).toContainText(/On the server until \d+ \w+, then only in copies people opened\./);
    const follow = panel.getByTestId("thread-follow");
    const before = await follow.getAttribute("aria-pressed");
    await follow.click();
    await expect(follow).toHaveAttribute("aria-pressed", before === "true" ? "false" : "true");
    await expect(page.getByTestId("thread-composer")).toHaveAttribute("placeholder", "Reply to the thread");
    await expect(panel).toContainText("replies stay in the thread · the conversation shows a reply count");
  });

  test("composer stays clear: no chip or standing hints; audience line only when it changed", async ({ page }) => {
    await open(page, "#offshore~n7edv4");
    await expect(composer(page)).toHaveAttribute("placeholder", /Write to #offshore~n7edv4 · \/ for commands/);
    await expect(page.locator(".prompt")).toHaveCount(0);
    await expect(page.getByTestId("composer-hints")).toHaveText("");
    await expect(page.getByTestId("audience-line")).toHaveCount(0);
    // someone is added: say so once, above the box
    await composer(page).fill("/invite ruffles");
    await composer(page).press("Enter");
    const line = page.getByTestId("audience-line");
    await expect(line).toContainText("ruffles joined");
    await expect(line).toContainText("now sealed for blackberry, granny, ruffles and you");
    // writing to the new audience acknowledges it
    await composer(page).fill("welcome, ruffles");
    await composer(page).press("Enter");
    await expect(line).toHaveCount(0);
  });

  test("command receipt: pills, ready, catalog rows; signature only without catalog text", async ({ page }) => {
    await open(page);
    await composer(page).fill("/kick scarlet spamming the feed");
    const r = page.getByTestId("command-receipt");
    await expect(r).toBeVisible();
    await expect(page.getByTestId("audience-line")).toHaveCount(0);
    await expect(r.getByTestId("receipt-pill").first()).toContainText(/nick\s*scarlet/);
    await expect(r.getByTestId("receipt-state")).toContainText("ready");
    await expect(r).toContainText("what happens");
    await expect(r).toContainText("Removes scarlet from #general");
    await expect(r).toContainText("can't be undone");
    // missing argument
    await composer(page).fill("/kick ");
    await expect(r.getByTestId("receipt-state")).toContainText("needs nick");
    // no catalog text: signature and usage only
    await composer(page).fill("/me waves");
    await expect(r.getByTestId("receipt-pill").first()).toContainText(/text\s*waves/);
    await expect(r).not.toContainText("what happens");
    // Esc clears
    await composer(page).press("Escape");
    await expect(composer(page)).toHaveValue("");
    await expect(page.getByTestId("audience-line")).toHaveCount(0);
  });

  test("combobox ARIA for command autocomplete; Tab completes only after a word", async ({ page }) => {
    await open(page);
    await composer(page).fill("/jo");
    await expect(composer(page)).toHaveAttribute("role", "combobox");
    await expect(composer(page)).toHaveAttribute("aria-expanded", "true");
    const active = await composer(page).getAttribute("aria-activedescendant");
    await expect(page.locator(`#${active}`)).toContainText("/join");
    await composer(page).press("Tab");
    await expect(composer(page)).toHaveValue("/join ");
    await expect(composer(page)).toHaveAttribute("aria-expanded", "false");
    // a nick after a word: completes
    await composer(page).fill("bla");
    await composer(page).press("Tab");
    await expect(composer(page)).toHaveValue("blackberry: ");
    // after a space or in an empty composer, Tab moves focus on (audit A2)
    await composer(page).fill("");
    await composer(page).press("Tab");
    await expect(composer(page)).not.toBeFocused();
  });

  test("my line: the ⓘ popover says what rainshadow can't know; edits keep the original", async ({ page }) => {
    await open(page);
    await send(page, "I can swap with granny if the train is late");
    const id = await lines(page).filter({ hasText: "swap with granny" }).getAttribute("data-msgid");
    const mine = msgs(page).locator(`[data-msgid="${id}"]`);
    await mine.hover();
    await expect(mine.getByTestId("path-word")).toHaveAccessibleName("About this message");
    await mine.getByTestId("path-word").click();
    const path = page.getByTestId("message-path");
    await expect(path).toContainText("Sealed for the people in #general at the time");
    // who they were is behind a toggle, never today's members in the headline
    await expect(path).not.toContainText("blackberry");
    await path.getByTestId("sealed-who-toggle").click();
    await expect(path.getByTestId("sealed-who")).toContainText("Recorded on");
    await expect(path.getByTestId("sealed-who")).toContainText("blackberry");
    await expect(path).toContainText("Sent to 127.0.0.1:7878, which keeps the sealed copy 14 days");
    await expect(path).toContainText("Read? rainshadow can't know. The server is never told who fetched it.");
    await expect(path).not.toContainText("drop");
    await page.keyboard.press("Escape");
    await expect(path).toHaveCount(0);
    await mine.hover();
    await mine.getByTestId("act-edit").click();
    const box = mine.getByRole("textbox", { name: "Edit message" });
    await box.fill("I can swap with granny if the train is very late");
    await box.press("Enter");
    await expect(mine.getByTestId("edited")).toHaveAttribute("title", "Everyone who received the original still has it.");
  });

  test("others' lines have the ⓘ too, and the popover stays inside the window", async ({ page }) => {
    await open(page);
    // the first message in the channel: its popover can't go above the window, so it flips below
    const first = msgs(page).locator('[data-testid="line"][data-kind="privmsg"]').first();
    await first.hover();
    await first.getByTestId("path-word").click();
    const path = page.getByTestId("message-path");
    await expect(path).toContainText("Written by blackberry, sealed for the people in #general at the time");
    await expect(path).toContainText("Nobody is told you read it");
    const box = (await path.boundingBox())!;
    const vp = page.viewportSize()!;
    expect(box.y).toBeGreaterThanOrEqual(0);
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.y + box.height).toBeLessThanOrEqual(vp.height);
    expect(box.x + box.width).toBeLessThanOrEqual(vp.width);
    // select mode: `i` opens it on anyone's line
    await page.keyboard.press("Escape");
    await composer(page).focus();
    await page.keyboard.press("Alt+ArrowUp");
    await page.keyboard.press("i");
    await expect(page.getByTestId("message-path")).toBeVisible();
  });

  test("offline: queued lines say so in words; the composer says when they go", async ({ page }) => {
    await open(page, "#general", `${APP}&offline`);
    await send(page, "on the train, no signal");
    const q = lines(page).filter({ hasText: "on the train" });
    await expect(q).toHaveAttribute("data-state", "pending");
    await expect(q.getByTestId("line-pending")).toHaveText(/queued/);
    await expect(page.getByTestId("composer-hints")).toContainText("offline · sends when the server is back");
  });

  test("empty channel teaches where things live and who can read them", async ({ page }) => {
    await open(page);
    await send(page, "/join #brand-new");
    await expect(page.getByTestId("buffer-title")).toContainText("#brand-new");
    const empty = msgs(page).getByTestId("empty-state");
    await expect(empty).toContainText("Quiet up here.");
    await expect(empty).toContainText("sealed for its members on this Mac");
  });
  test("Mark unread on the buffer on screen holds until I scroll, not when new lines arrive", async ({ page }) => {
    await open(page);
    const say = (text: string) =>
      page.evaluate((t) => (globalThis as unknown as { __rainshadowMock: { say: (b: string, n: string, x: string) => void } }).__rainshadowMock.say("#general", "ruffles", t), text);
    const row = page.getByTestId("buf-#general");
    const l = lines(page).filter({ hasText: "morning, pod" });
    await l.hover();
    await l.getByTestId("act-unread").click();
    await expect(row).toHaveClass(/\bunread\b/);
    // a new line scrolls the list to the bottom by itself: the hold stays
    await say("still here");
    await expect(lines(page).filter({ hasText: "still here" })).toHaveCount(1);
    await page.waitForTimeout(300);
    await expect(row).toHaveClass(/\bunread\b/);
    // my own scrolling ends it: the next line on screen is read
    await msgs(page).hover();
    await page.mouse.wheel(0, -200);
    await say("and now?");
    await expect(row).not.toHaveClass(/\bunread\b/);
  });
});
