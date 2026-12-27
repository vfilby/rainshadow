// End-to-end UI flows against `vite` + MockBackend (no server, no crypto). GUI.md §9.
import { expect, test, type Page } from "@playwright/test";

const APP = "/?fresh&botdelay=60&joindelay=400";

async function open(page: Page, url = APP) {
  await page.goto(url);
  await expect(page.getByTestId("shell")).toBeVisible();
}

const composer = (page: Page) => page.getByTestId("composer");
const lines = (page: Page) => page.getByTestId("messages").getByTestId("line");

async function send(page: Page, text: string) {
  await composer(page).fill(text);
  await composer(page).press("Enter");
}

test.describe("rainshadow desktop", () => {
  test("first run: create a network with a creation link @webkit", async ({ page }) => {
    await page.goto("/?fresh&empty");
    await expect(page.getByTestId("first-run")).toBeVisible();
    // one smart field: the link says it's a creation link (fe-flows, REDESIGN §7)
    await page.getByTestId("server-explainer").locator("summary").click();
    await expect(page.getByTestId("server-explainer")).toContainText("rainshadow-server --db rainshadow.db ticket");
    await page.getByTestId("link-field").fill("rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=Tk_9-a");
    await page.getByTestId("link-next").click();
    await expect(page.getByTestId("create-network-form")).toContainText("network on 127.0.0.1:7878");
    await page.getByTestId("network-name").fill("kpod");
    await page.getByTestId("network-nick").fill("alice");
    await page.getByTestId("create-network-submit").click();
    await expect(page.getByTestId("shell")).toBeVisible();
    await expect(page.getByTestId("buffer-title")).toHaveText("kpod");
    await expect(page.getByTestId("messages")).toContainText("created network kpod");
    // the network band says who I am there (the composer carries no nick chip)
    await expect(page.getByRole("region", { name: "Network kpod" })).toContainText("as alice");
  });

  test("first run: inline errors for a bad or used creation link", async ({ page }) => {
    await page.goto("/?fresh&empty");
    await page.getByTestId("link-field").fill("http://127.0.0.1:7878");
    await page.getByTestId("link-next").click();
    await expect(page.getByRole("alert")).toContainText("isn't a rainshadow link");
    // an invite link isn't an error any more: it goes to the join step
    await page.getByTestId("link-field").fill("rainshadow://127.0.0.1:7878/join?v=3&tls=0&s=cd&fp=Wsb4oHXKp4LPeECH2HAqDA");
    await page.getByTestId("link-next").click();
    await expect(page.getByTestId("first-run")).toContainText("Check who invited you");
    await expect(page.getByTestId("first-run")).toBeVisible();
  });

  test("a creation link works once; the second use explains why it failed", async ({ page }) => {
    await open(page);
    const link = "rainshadow://relay.example:7878/create?v=3&tls=0&t=once";
    await send(page, `/network create ${link} kpod`);
    await expect(page.getByTestId("buffer-title")).toHaveText("kpod");
    await page.getByTestId("add-network").click();
    const dlg = page.getByTestId("create-network-dialog");
    await expect(dlg).toContainText("/network create <link> <name> [nick]");
    await dlg.getByTestId("link-field").fill(link);
    await dlg.getByTestId("link-next").click();
    await dlg.getByTestId("network-name").fill("again");
    await dlg.getByTestId("create-network-submit").click();
    await expect(dlg.getByTestId("create-error")).toContainText("unknown, already used or expired. Ask the server's owner for a new one.");
  });

  test("send a message and get a threaded bot reply @webkit", async ({ page }) => {
    await open(page);
    await expect(page.getByTestId("buffer-title")).toHaveText("#general");
    await send(page, "anyone awake?");
    await expect(lines(page).filter({ hasText: "anyone awake?" })).toHaveCount(1);
    // the bot answers in a thread (question mark) → thread link on my line
    const mine = lines(page).filter({ hasText: "anyone awake?" });
    await expect(mine.getByTestId("thread-link")).toHaveText(/1 reply/);
    await mine.getByTestId("thread-link").click();
    const panel = page.getByTestId("thread-panel");
    await expect(panel).toBeVisible();
    // the root once, as the subject; the reply below it (REDESIGN §2.3)
    await expect(panel.getByTestId("thread-root")).toContainText("anyone awake?");
    await expect(panel.getByTestId("line")).toHaveCount(1);
    // reply from the thread composer
    await page.getByTestId("thread-composer").fill("thanks, orca");
    await page.getByTestId("thread-composer").press("Enter");
    await expect(panel.getByTestId("line").filter({ hasText: "thanks, orca" })).toHaveCount(1);
    await expect(mine.getByTestId("thread-link")).toHaveText(/2 replies/);
    // Esc closes the thread; the right column stays closed (REDESIGN §0: closed by default)
    await page.keyboard.press("Escape");
    await expect(panel).toBeHidden();
    await expect(page.getByTestId("nicklist")).toHaveCount(0);
  });

  test("a bot at work shows at the bottom of the list until it answers, and the setting hides it", async ({ page }) => {
    await open(page, "/?fresh&botdelay=1500");
    await send(page, "status report");
    const act = page.getByTestId("messages").getByTestId("activity-bottom");
    await expect(act).toHaveText(/^\S+ is thinking…$/);
    await expect(act).toHaveAttribute("aria-live", "polite");
    await expect(lines(page).filter({ hasText: "status report" })).toHaveCount(1);
    // not in the composer any more
    await expect(page.getByTestId("composer-hints")).not.toContainText("thinking");
    await expect(act).toHaveCount(0, { timeout: 5000 });
    // Settings › Show bot activity off: nothing shows.
    await page.getByTestId("open-settings").click();
    await page.getByTestId("set-bot-activity").uncheck();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("settings-dialog")).toBeHidden();
    await send(page, "another report?");
    await expect(lines(page).filter({ hasText: "another report?" })).toHaveCount(1);
    // (the bot is still at work for a second; a retrying expect would just wait it out)
    await page.waitForTimeout(300);
    expect(await act.count()).toBe(0);
    expect(await page.getByTestId("activity-inline").count()).toBe(0);
  });

  test("a bot answering in a thread shows under the message, opens it, and sits at the thread's bottom", async ({ page }) => {
    await open(page, "/?fresh&botdelay=2500");
    await send(page, "who has the tide table?");
    const mine = lines(page).filter({ hasText: "who has the tide table?" });
    const inline = mine.getByTestId("activity-inline");
    await expect(inline).toHaveText(/^\S+: looking it up…$/);
    await expect(inline).toHaveAttribute("aria-live", "polite");
    await expect(page.getByTestId("messages").getByTestId("activity-bottom")).toHaveCount(0);
    await inline.click();
    const panel = page.getByTestId("thread-panel");
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId("thread-activity")).toHaveText(/^\S+: looking it up…$/);
    // neither composer carries it
    await expect(page.getByTestId("composer-hints").first()).not.toContainText("looking it up");
    await expect(panel.getByTestId("composer-hints")).not.toContainText("looking it up");
    // the answer clears both
    await expect(panel.getByTestId("line")).toHaveCount(1, { timeout: 5000 });
    await expect(panel.getByTestId("thread-activity")).toHaveCount(0);
    await expect(inline).toHaveCount(0);
    await expect(mine.getByTestId("thread-link")).toHaveText(/1 reply/);
  });

  test("a reply in a thread gets the line under it, not under the thread's first message", async ({ page }) => {
    await open(page, "/?fresh&botdelay=2500");
    // replies shown in the list, so the newest message of the thread is one
    await page.getByTestId("open-settings").click();
    await page.getByTestId("set-threads-inline").check();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("settings-dialog")).toBeHidden();
    await send(page, "who has the tide table?");
    // (replies inline quote their parent, so the root is the first line with its text)
    const root = lines(page).filter({ hasText: "who has the tide table?" }).first();
    await expect(root.getByTestId("activity-inline")).toHaveText(/^\S+: looking it up…$/);
    // the answer lands in the thread; reply there with another question
    await expect(root.getByTestId("activity-inline")).toHaveCount(0, { timeout: 5000 });
    await root.hover();
    await root.getByTestId("act-reply").click();
    const panel = page.getByTestId("thread-panel");
    await expect(panel).toBeVisible();
    await page.getByTestId("thread-composer").fill("and tomorrow?");
    await page.getByTestId("thread-composer").press("Enter");
    const reply = lines(page).filter({ hasText: "and tomorrow?" });
    const inline = reply.getByTestId("activity-inline");
    await expect(inline).toHaveText(/^\S+: looking it up…$/);
    await expect(root.getByTestId("activity-inline")).toHaveCount(0);
    await expect(page.getByTestId("messages").getByTestId("activity-bottom")).toHaveCount(0);
    await expect(panel.getByTestId("thread-activity")).toHaveText(/^\S+: looking it up…$/);
    // clicking it opens the thread by its root
    await page.keyboard.press("Escape");
    await expect(panel).toBeHidden();
    await inline.click();
    await expect(panel.getByTestId("thread-root")).toContainText("who has the tide table?");
    await expect(inline).toHaveCount(0, { timeout: 5000 });
  });

  test("reply via hover action, react, and toggle the reaction off", async ({ page }) => {
    await open(page);
    const target = lines(page).filter({ hasText: "mailboxes rotate every epoch" });
    await target.hover();
    await target.getByTestId("act-react").click();
    await expect(page.getByTestId("reaction-picker")).toBeVisible();
    await page.getByRole("button", { name: "React eyes" }).click();
    const chip = target.getByTestId("reaction");
    // reactions name people (calm P9, audit A9)
    await expect(chip).toHaveText(/👀\s*you/);
    await expect(chip).toHaveAttribute("aria-label", "👀 from you");
    await expect(chip).toHaveAttribute("aria-pressed", "true");
    await chip.click();
    await expect(target.getByTestId("reaction")).toHaveCount(0);

    await target.hover();
    await target.getByTestId("act-reply").click();
    await expect(page.getByTestId("thread-panel")).toBeVisible();
    await expect(page.getByTestId("thread-composer")).toBeFocused();
  });

  test("↑ walks input history; ⌥↑ then e edits my last message", async ({ page }) => {
    await open(page);
    await send(page, "teh orca");
    await expect(lines(page).filter({ hasText: "teh orca" })).toHaveCount(1);
    // ↑ in an empty composer: input history, like the TUI (REDESIGN §0)
    await composer(page).press("ArrowUp");
    await expect(composer(page)).toHaveValue("teh orca");
    await composer(page).fill("");
    // ⌥↑ selects the newest line (the bot's answer), ↑ moves to mine, e edits it in place
    await expect(lines(page).last()).not.toContainText("teh orca");
    await composer(page).press("Alt+ArrowUp");
    await page.keyboard.press("ArrowUp");
    const id = await lines(page).filter({ hasText: "teh orca" }).getAttribute("data-msgid");
    const mine = page.locator(`[data-msgid="${id}"]`);
    await expect(mine).toBeFocused();
    await page.keyboard.press("e");
    const box = mine.getByRole("textbox", { name: "Edit message" });
    await expect(box).toHaveValue("teh orca");
    await box.fill("the orca");
    await box.press("Enter");
    // by id: a bot's reply may say "the pod says" too
    await expect(mine).toContainText("the orca");
    await expect(mine).toContainText("(edited)");
    await expect(lines(page).filter({ hasText: "teh orca" })).toHaveCount(0);
  });

  test("slash commands: autocomplete, /me, usage errors inline", async ({ page }) => {
    await open(page);
    await composer(page).fill("/jo");
    await expect(page.getByTestId("command-ac")).toContainText("/join");
    await composer(page).press("Tab");
    await expect(composer(page)).toHaveValue("/join ");
    await composer(page).fill("/me spyhops");
    await composer(page).press("Enter");
    await expect(lines(page).filter({ hasText: "spyhops" })).toHaveAttribute("data-kind", "action");
    await composer(page).fill("/nick");
    await composer(page).press("Enter");
    await expect(page.getByTestId("composer-error")).toContainText("usage: /nick");
  });

  test("tab completes nicks", async ({ page }) => {
    await open(page);
    await composer(page).fill("bla");
    await composer(page).press("Tab");
    await expect(composer(page)).toHaveValue("blackberry: ");
  });

  test("invite dialog copies the link to the clipboard", async ({ page }) => {
    await open(page);
    await page.keyboard.press("ControlOrMeta+i");
    const dlg = page.getByTestId("invite-dialog");
    await expect(dlg).toBeVisible();
    // a link is minted only on request (audit U2)
    await page.getByTestId("create-invite").click();
    const link = await page.getByTestId("invite-link").inputValue();
    expect(link).toMatch(/^rainshadow:\/\/127\.0\.0\.1:7878\/join\?v=3&/);
    expect(link).not.toContain("tok=");
    await expect(page.getByTestId("invite-fp")).toHaveText(/^\s*([0-9a-f]{4}\s+){7}[0-9a-f]{4}\s*$/);
    await page.getByTestId("copy-invite").click();
    await expect(page.getByTestId("copy-invite")).toHaveText(/Copied/);
    const clip = await page.evaluate(() => navigator.clipboard.readText());
    expect(clip).toBe(link);
    await page.getByTestId("see-invites").click();
    // the invites list names the slash command
    await expect(dlg).toContainText("/network invites");
  });

  test("join a network with a pasted (wrapped) invite link", async ({ page }) => {
    await open(page);
    await page.keyboard.press("ControlOrMeta+j");
    await expect(page.getByTestId("join-network-dialog")).toBeVisible();
    // what a terminal copy of a wrapped link looks like
    const mangled =
      "rainshadow://127.0.0.1:7878/join?v=3&tls=0       │\n          │   │ &s=rK91ninlvZe0LrKJZ4HImUTBPRZkbS5F-qkVoEvSFsY&fp=Wsb4oH   │\n   │ XKp4LPeECH2HAqDA";
    await page.getByTestId("link-field").fill(mangled);
    await page.getByTestId("link-next").click();
    await expect(page.getByTestId("join-network-dialog")).toContainText("127.0.0.1:7878");
    await page.getByTestId("join-nick").fill("bob");
    await page.getByTestId("join-submit").click();
    await expect(page.getByTestId("join-waiting")).toBeVisible();
    await expect(page.getByTestId("join-fp")).toHaveText(/^([0-9a-f]{4} ){7}[0-9a-f]{4}$/);
    await expect(page.getByTestId("pending-join")).toBeVisible();
    // the inviter admits us → dialog closes, we land in the new network
    await expect(page.getByTestId("join-network-dialog")).toBeHidden();
    await expect(page.getByTestId("buffer-title")).toHaveText(/^pod-/);
    await expect(page.getByTestId("pending-join")).toHaveCount(0);
  });

  test("create a channel from the dialog and with /join", async ({ page }) => {
    await open(page);
    await page.keyboard.press("ControlOrMeta+t");
    await expect(page.getByTestId("new-channel-dialog")).toBeVisible();
    await page.getByTestId("channel-name").fill("songs");
    await expect(page.getByTestId("join-instead")).toBeVisible(); // #songs exists
    // Spaces become dashes as you type, even mid-word.
    await page.getByTestId("channel-name").fill("");
    await page.getByTestId("channel-name").pressSequentially("trip planning");
    await expect(page.getByTestId("channel-name")).toHaveValue("trip-planning");
    await page.getByTestId("channel-name").press("Home");
    await page.getByTestId("channel-name").pressSequentially("pod ");
    await expect(page.getByTestId("channel-name")).toHaveValue("pod-trip-planning");
    await page.getByTestId("channel-name").fill("plans");
    await expect(page.getByTestId("channel-open")).toBeChecked(); // open is the default
    await page.getByTestId("channel-closed").check();
    await expect(page.getByTestId("new-channel-dialog")).toContainText("/join #plans secret");
    await page.getByTestId("create-channel").click();
    // A secret channel always shows its tag (from its group ID), and a lock in place of `#`.
    await expect(page.getByTestId("buffer-title")).toContainText(/^plans~[a-z2-7]{6}$/);
    await expect(page.getByTestId("buffer-title").getByRole("img", { name: "secret channel" })).toBeVisible();
    const row = page.locator('[data-testid^="buf-#plans~"]');
    await expect(row.locator('[data-icon="lock"]')).toBeVisible();
    await expect(row).toContainText("secret channel"); // for screen readers
    await expect(row.locator(".word")).toHaveCount(0); // the lock says it; no trailing word

    await send(page, "/join #rainshadow");
    await expect(page.getByTestId("buffer-title")).toHaveText("#rainshadow");
    await expect(page.getByTestId("buf-#rainshadow")).toHaveAttribute("aria-current", "page");
  });

  test("invite a network member to a channel", async ({ page }) => {
    await open(page);
    await page.getByTestId("buf-#offshore~n7edv4").click();
    await expect(page.getByTestId("member-count")).toHaveText("3 can read");
    await page.getByTestId("more-menu").click();
    await page.getByTestId("invite-to-channel").click();
    const dlg = page.getByTestId("invite-channel-dialog");
    await expect(dlg).toContainText("ruffles");
    await dlg.getByRole("radio", { name: /ruffles/ }).click();
    await expect(page.getByTestId("add-preview")).toContainText("If you add ruffles");
    await page.getByTestId("add-to-channel").click();
    await expect(dlg).toBeHidden();
    await expect(page.getByTestId("messages")).toContainText("tahlequah added ruffles") // a seam (C16), not a bare notice;
    await expect(page.getByTestId("member-count")).toHaveText("4 can read");
  });

  test("channels sharing a name: secret ones by tag, bare name is the open one", async ({ page }) => {
    await open(page);
    // In secret #offshore~n7edv4 already: a bare /join creates the open #offshore next to it.
    await send(page, "/join #offshore");
    await expect(page.getByTestId("buffer-title")).toHaveText("#offshore");
    await expect(page.getByTestId("buf-#offshore~n7edv4")).toBeVisible();
    // A second secret #offshore is another channel with its own tag.
    await send(page, "/join #offshore secret");
    await expect(page.getByTestId("buffer-title")).toContainText(/^offshore~[a-z2-7]{6}$/);
    await expect(page.locator('[data-testid^="buf-#offshore~"]')).toHaveCount(2);
    // The bare name still means the open one; a tag prefix picks a secret one.
    await send(page, "/msg #offshore to the open one");
    await page.getByTestId("buf-#offshore").click();
    await expect(page.getByTestId("messages")).toContainText("to the open one");
    await send(page, "/msg #offshore~n7edv4 to the first secret one");
    await page.getByTestId("buf-#offshore~n7edv4").click();
    await expect(page.getByTestId("messages")).toContainText("to the first secret one");
    // Leave the open one: now the bare name is ambiguous, and the error lists both.
    await page.getByTestId("buf-#offshore").click();
    await send(page, "/part");
    await expect(page.getByTestId("buf-#offshore")).toHaveCount(0);
    await page.getByTestId("buf-#offshore~n7edv4").click();
    await send(page, "/msg #offshore hello?");
    await expect(page.getByTestId("composer-error")).toContainText("#offshore~n7edv4");
    await expect(page.getByTestId("composer-error")).toContainText("could be any of");
  });

  test("channel directory joins an open channel", async ({ page }) => {
    await open(page);
    await send(page, "/list");
    const dlg = page.getByTestId("directory-dialog");
    await expect(dlg).toContainText("#songs");
    await expect(dlg).toContainText("calls, dialects");
    await page.getByTestId("dir-join-#songs").click();
    await expect(page.getByTestId("buffer-title")).toHaveText("#songs");
    await expect(page.getByTestId("topic")).toContainText("calls, dialects");
  });

  test("channel settings: rename, invite-only and group", async ({ page }) => {
    await open(page);
    // the directory shows invite-only channels without a Join button
    await send(page, "/list");
    const dir = page.getByTestId("directory-dialog");
    await expect(page.getByTestId("dir-invite-only-#council")).toBeVisible();
    await expect(dir.getByTestId("dir-join-#council")).toHaveCount(0);
    await page.keyboard.press("Escape");
    // groups are a faint inline divider; they fold only past 5 channels (REDESIGN §2.1)
    await expect(page.getByTestId("group-jpod-Projects")).toBeVisible();
    await expect(page.getByTestId("buf-#shallows")).toBeVisible();
    // manage #general from its title bar's settings icon
    await page.getByTestId("open-channel-settings").click();
    // the settings entry point opens Details on its Settings tab (REDESIGN §6)
    const dlg = page.getByTestId("details-dialog");
    await page.getByTestId("channel-settings-name").fill("lobby");
    await page.getByTestId("channel-settings-invite-only").check();
    await page.getByTestId("channel-settings-group").fill("Projects");
    await expect(dlg).toContainText("/rename #lobby");
    await page.getByTestId("channel-settings-save").click();
    await expect(dlg).toBeHidden();
    await expect(page.getByTestId("buffer-title")).toContainText("#lobby");
    await expect(page.getByTestId("title-invite-only")).toBeVisible();
    await expect(page.getByTestId("buf-#lobby")).toHaveAttribute("aria-current", "page");
    await expect(page.getByTestId("invite-only-#lobby")).toBeVisible();
    await expect(page.getByTestId("messages")).toContainText("tahlequah renamed #general to #lobby");
    // read-only where I can't manage it
    await page.getByTestId("buf-#watch").click();
    await page.getByTestId("open-channel-settings").click();
    await expect(page.getByTestId("channel-settings-note")).toContainText("Only the channel's creator or a network op");
    await page.keyboard.press("Escape");
    await page.getByTestId("buf-#offshore~n7edv4").click();
    await page.getByTestId("open-channel-settings").click();
    await expect(page.getByTestId("channel-settings-note")).toContainText("Secret channels can't be renamed");
  });

  test("quick switcher, ⌘1..9 and ⌘[ ⌘]", async ({ page }) => {
    await open(page);
    await page.keyboard.press("ControlOrMeta+k");
    await expect(page.getByTestId("switcher")).toBeVisible();
    await page.getByTestId("switcher-input").fill("wat");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("buffer-title")).toHaveText("#watch");
    // open a query with someone through the switcher
    await page.keyboard.press("ControlOrMeta+k");
    await page.getByTestId("switcher-input").fill("ruffles");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("buffer-title")).toHaveText("ruffles");
    // ⌘1–9 follow the sidebar numbers (no network rows); ⌘[ ⌘] are back and forward
    await page.keyboard.press("ControlOrMeta+1");
    await expect(page.getByTestId("buffer-title")).toHaveText("#general");
    await page.keyboard.press("ControlOrMeta+[");
    await expect(page.getByTestId("buffer-title")).toHaveText("ruffles");
    await page.keyboard.press("ControlOrMeta+]");
    await expect(page.getByTestId("buffer-title")).toHaveText("#general");
  });

  test("command palette: scopes, joining, commands and actions", async ({ page }) => {
    await open(page);
    const input = page.getByTestId("switcher-input");
    const items = page.getByTestId("palette-item");
    // # lists channels, including directory ones to join
    await page.keyboard.press("ControlOrMeta+k");
    await input.fill("#so");
    await expect(items.first()).toContainText("join · jpod");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("buffer-title")).toHaveText("#songs");
    // / lists commands: no-argument ones run
    await page.keyboard.press("ControlOrMeta+k");
    await input.fill("/ids");
    await expect(items.first()).toContainText("/ids");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("switcher")).toBeHidden();
    await send(page, "with ids");
    await expect(lines(page).filter({ hasText: "with ids" }).locator(".id")).toHaveCount(1);
    // ... the rest put the command in the composer to finish
    await page.keyboard.press("ControlOrMeta+k");
    await input.fill("/topic");
    await expect(items.first()).toContainText("/topic");
    await page.keyboard.press("Enter");
    await expect(composer(page)).toHaveValue("/topic ");
    await composer(page).fill("");
    // app actions open their dialog
    await page.keyboard.press("ControlOrMeta+k");
    await input.fill("settings");
    await expect(items.first()).toContainText("Settings…");
    await page.keyboard.press("Enter");
    await expect(page.getByRole("dialog", { name: /settings/i })).toBeVisible();
    await page.keyboard.press("Escape");
    // @ lists people
    await page.keyboard.press("ControlOrMeta+k");
    await input.fill("@ruf");
    await expect(items).toHaveCount(1);
    await expect(items.first()).toContainText("ruffles");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("buffer-title")).toHaveText("ruffles");
  });

  test("sidebar lists channels, then direct messages, under their headings", async ({ page }) => {
    await open(page);
    const net = page.getByRole("region", { name: "Network jpod" });
    const order = await net.locator(".row").evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")));
    expect(order.indexOf("buf-#general")).toBeLessThan(order.indexOf("buf-blackberry"));
    expect(order.indexOf("buf-#shallows")).toBeLessThan(order.indexOf("buf-blackberry"));
    await expect(net.getByTestId("sub-channels-jpod")).toHaveText("channels");
    await expect(net.getByTestId("sub-direct-jpod")).toHaveText("direct messages");
  });

  test("messages render markdown", async ({ page }) => {
    await open(page);
    await send(page, "a **bold** _move_ with `code` and [docs](https://ex.org/d)");
    const l = lines(page).filter({ hasText: "bold" }).last();
    await expect(l.locator(".md-b")).toHaveText("bold");
    await expect(l.locator(".md-i")).toHaveText("move");
    await expect(l.locator("code.md-code")).toHaveText("code");
    await expect(l.locator(".md-link")).toHaveText("docs");
    await expect(l.locator(".md-href")).toHaveText(" (https://ex.org/d)");
    await expect(l).not.toContainText("**");
    // a click opens the link through the bridge, never in the webview
    await expect(l.locator("a.md-link")).toHaveAttribute("href", "https://ex.org/d");
    await l.locator("a.md-link").click();
    type Mock = { __rainshadowMock: { linksOpened: string[] } };
    await expect.poll(() => page.evaluate(() => (globalThis as unknown as Mock).__rainshadowMock.linksOpened)).toEqual(["https://ex.org/d"]);
    await expect(page).toHaveURL(/localhost|127\.0\.0\.1/);
    await expect(composer(page)).toBeVisible();
    // `o` on the selected line opens its first link too (⌥↑ lands on the bot's reply; one up is mine)
    await composer(page).press("Alt+ArrowUp");
    const mode = page.getByTestId("select-mode");
    for (let i = 0; i < 3 && !(await mode.textContent())?.includes("open link"); i++) await page.keyboard.press("ArrowUp");
    await expect(mode).toContainText("open link");
    await page.keyboard.press("o");
    await expect.poll(() => page.evaluate(() => (globalThis as unknown as Mock).__rainshadowMock.linksOpened.length)).toBe(2);
    await page.keyboard.press("Escape");
    // blocks: lists, quotes, code
    await composer(page).fill("steps:");
    await composer(page).press("Shift+Enter");
    await composer(page).pressSequentially("- one");
    await composer(page).press("Shift+Enter");
    await composer(page).pressSequentially("> quoted");
    await composer(page).press("Enter");
    const b = lines(page).filter({ hasText: "steps:" }).last();
    await expect(b.locator(".md-bullet")).toHaveText("•one");
    await expect(b.locator(".md-quote")).toHaveText("quoted");
  });

  test("unread badges clear when the buffer is opened", async ({ page }) => {
    await open(page);
    const q = page.getByTestId("buf-blackberry");
    await expect(q.locator(".count")).toHaveText("1");
    await q.click();
    await expect(page.getByTestId("buffer-title")).toHaveText("blackberry");
    await expect(q.locator(".count")).toHaveCount(0);
    await expect(page.getByTestId("new-divider")).toBeVisible();
  });

  test("scrolling up loads older history until the start", async ({ page }) => {
    await open(page);
    await page.getByTestId("buf-#watch").click();
    await expect(lines(page).last()).toContainText("all quiet on the wall");
    await expect(page.getByTestId("load-older")).toBeVisible();
    await expect(lines(page).filter({ hasText: "watch log 1: nothing stirs" })).toHaveCount(0);
    // scrolling to the top pages in older history (the button does the same)
    await page.getByTestId("messages").evaluate((el) => el.scrollTo({ top: 0 }));
    await expect(lines(page).filter({ hasText: "watch log 1: nothing stirs" })).toHaveCount(1);
    // the view stays where the reader was: the old first line is still near the top
    await expect(lines(page).filter({ hasText: "watch log 61: nothing stirs" })).toBeInViewport();
    await expect(page.getByTestId("load-older")).toHaveCount(0);
    await expect(page.getByTestId("messages")).toContainText("The beginning of #watch");
  });

  test("theme switching in settings", async ({ page }) => {
    await page.emulateMedia({ colorScheme: "dark" });
    await open(page);
    await page.getByTestId("open-settings").click();
    await expect(page.getByTestId("settings-dialog")).toBeVisible();
    await page.getByTestId("theme-light").click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    const bg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    expect(bg).toBe("rgb(243, 238, 226)"); // sandstone paper (identity tokens)
    await page.getByTestId("theme-dark").click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await page.getByTestId("theme-system").click();
    await expect(page.locator("html")).not.toHaveAttribute("data-theme", /./);
    await page.getByTestId("font-monospace").click();
    await expect(page.locator("html")).toHaveAttribute("data-font", "monospace");
    await expect(page.getByTestId("about")).toContainText("mock backend");
  });

  test("message font, message size and text size in settings", async ({ page }) => {
    await open(page);
    await page.getByTestId("open-settings").click();
    const html = page.locator("html");
    const fontOf = (sel: string) => page.evaluate((s) => getComputedStyle(document.querySelector(s)!).fontFamily, sel);
    // the composer and message text follow --font-msg
    await page.getByTestId("font-serif").click();
    await expect(html).toHaveAttribute("data-font", "serif");
    expect(await fontOf("[data-testid=composer]")).toMatch(/serif|New York|Georgia/i);
    // a custom family: quoted, with the system stack behind it; a bogus one falls back to it
    await page.getByTestId("font-custom").click();
    await expect(page.getByTestId("custom-font")).toBeVisible();
    await page.getByTestId("custom-font").fill('Iosevka"; } body { color: red');
    await page.getByTestId("custom-font").press("Enter");
    await expect(page.getByTestId("custom-font")).toHaveValue("Iosevka body color red");
    expect(await html.evaluate((el) => el.style.getPropertyValue("--font-custom"))).toBe('"Iosevka body color red"');
    expect(await fontOf("[data-testid=composer]")).toContain('"Iosevka body color red"');
    expect(await page.evaluate(() => getComputedStyle(document.body).color)).not.toBe("rgb(255, 0, 0)");
    await page.getByTestId("font-system").click();
    await expect(html).toHaveAttribute("data-font", "system");
    expect(await html.evaluate((el) => el.style.getPropertyValue("--font-custom"))).toBe("");
    // message size reaches the Letter layout (it used to be fixed at 14.5px) and Log
    const sizeOf = (sel: string) => page.evaluate((s) => getComputedStyle(document.querySelector(s)!).fontSize, sel);
    await page.getByTestId("font-size").fill("17");
    await expect(page.getByTestId("settings-dialog")).toContainText("17px");
    expect(await html.evaluate((el) => el.style.getPropertyValue("--msg-size"))).toBe("17px");
    expect(await sizeOf("[data-testid=messages] .line.letter")).toBe("18.5px");
    // text size: CSS zoom on the root in a browser (the app zooms the webview natively)
    await page.getByTestId("ui-scale").fill("120");
    await expect(page.getByTestId("settings-dialog")).toContainText("120%");
    expect(await html.evaluate((el) => el.style.getPropertyValue("zoom"))).toBe("1.2");
    await page.keyboard.press("ControlOrMeta+=");
    await expect(page.getByTestId("settings-dialog")).toContainText("130%");
    await page.keyboard.press("ControlOrMeta+-");
    await page.keyboard.press("ControlOrMeta+-");
    await expect(page.getByTestId("settings-dialog")).toContainText("110%");
    await page.getByTestId("ui-scale-reset").click();
    await expect(page.getByTestId("settings-dialog")).toContainText("100%");
    expect(await html.evaluate((el) => el.style.getPropertyValue("zoom"))).toBe("");
    await expect(page.getByTestId("ui-scale-reset")).toHaveCount(0);
  });

  test("search finds messages and jumps to them", async ({ page }) => {
    await open(page);
    await page.keyboard.press("ControlOrMeta+f");
    await page.getByTestId("search-input").fill("409");
    await page.getByTestId("search-input").press("Enter");
    const results = page.getByTestId("search-results");
    await expect(results).toContainText("the server says: 409");
    await results.getByRole("button").first().click();
    await expect(page.getByTestId("search-dialog")).toBeHidden();
    // A reply: threads live in the panel by default, so search opens the thread there.
    const panel = page.getByTestId("thread-panel");
    await expect(panel.getByTestId("line").filter({ hasText: "the server says: 409" })).toBeInViewport();
  });

  test("pasting an invite link into a channel offers to join instead of sending", async ({ page }) => {
    await open(page);
    await composer(page).fill("rainshadow://127.0.0.1:7878/join?v=3&tls=0&s=cd&fp=Wsb4oHXKp4LPeECH2HAqDA");
    await composer(page).press("Enter");
    await expect(page.getByTestId("invite-hint")).toBeVisible();
    await expect(lines(page).filter({ hasText: "rainshadow://" })).toHaveCount(0);
    await page.getByRole("button", { name: "Join network…" }).click();
    await expect(page.getByTestId("join-link")).toHaveValue(/^rainshadow:\/\//);
  });

  test("pasting a creation link into a channel offers to create a network", async ({ page }) => {
    await open(page);
    await composer(page).fill("rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=Tk_9-a");
    await composer(page).press("Enter");
    await expect(page.getByTestId("invite-hint")).toContainText("This is a creation link");
    await page.getByRole("button", { name: "Create network…" }).click();
    await expect(page.getByTestId("creation-link")).toHaveValue("rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=Tk_9-a");
  });

  test("data dir locked by another client: blocking screen, then retry", async ({ page }) => {
    await page.goto("/?fresh&locked");
    const screen = page.getByTestId("startup-error");
    await expect(screen).toBeVisible();
    await expect(screen).toContainText("already open in another rainshadow client");
    await page.getByTestId("retry-startup").click();
    await expect(page.getByTestId("shell")).toBeVisible();
  });

  test("leave a network from its menu", async ({ page }) => {
    await open(page);
    await page.getByTestId("net-lpod").hover();
    await page.getByRole("button", { name: "More for lpod" }).click();
    await page.getByRole("menuitem", { name: "Leave network…" }).click();
    await page.getByTestId("confirm-leave").click();
    await expect(page.getByTestId("net-lpod")).toHaveCount(0);
    await expect(page.getByTestId("buf-#watch")).toHaveCount(0);
  });

  test("menu actions and notification click-through arrive on rainshadow://app", async ({ page }) => {
    await open(page);
    await page.evaluate(() => {
      const m = (globalThis as unknown as { __rainshadowMock: { emitApp: (e: unknown) => void } }).__rainshadowMock;
      m.emitApp({ type: "menu", action: "toggle_nicklist" });
    });
    // the menu's Who Can Read opens the Details sheet on Members
    await expect(page.getByTestId("nicklist")).toBeVisible();
    await page.evaluate(async () => {
      const m = (globalThis as unknown as { __rainshadowMock: { emitApp: (e: unknown) => void; buffers: () => Promise<Array<{ id: unknown; title: string }>> } }).__rainshadowMock;
      const q = (await m.buffers()).find((b) => b.title === "blackberry")!;
      m.emitApp({ type: "open_buffer", buffer: q.id });
    });
    await expect(page.getByTestId("buffer-title")).toHaveText("blackberry");
  });

  test("server unreachable shows an offline indicator", async ({ page }) => {
    await open(page, `${APP}&offline`);
    await expect(page.getByTestId("offline")).toBeVisible();
  });

  // ----- G3 review follow-ups -----

  test("dev mode: Settings toggle, Dev panel with the mock's IDs, fingerprints in the nick list", async ({ page }) => {
    await open(page);
    await expect(page.getByTestId("open-dev")).toHaveCount(0);
    await expect(page.getByTestId("nick-fp")).toHaveCount(0);
    await page.getByTestId("open-settings").click();
    await page.getByTestId("set-dev-mode").check();
    await page.keyboard.press("Escape");
    await page.keyboard.press("ControlOrMeta+Shift+L");
    await expect(page.getByTestId("nick-fp").first()).toHaveText(/^[0-9a-f]{8}$/);
    await page.keyboard.press("Escape");
    await page.getByTestId("open-dev").click();
    const dev = page.getByTestId("dev-dialog");
    await expect(dev).toContainText("Dev · jpod");
    await expect(dev.getByTestId("dev-generation")).toHaveText("0");
    await expect(dev.getByTestId("dev-network-id")).toHaveText(/^[0-9a-f]{32}$/);
    await expect(dev.getByTestId("dev-write-key")).toHaveText(/^[0-9a-f]{16}$/);
    await expect(dev.getByTestId("dev-buffer")).toContainText("#general");
    await expect(dev.getByTestId("dev-group-id")).toHaveText(/^[0-9a-f]{32}$/);
    await expect(dev.getByTestId("dev-members")).toContainText("blackberry");
    await dev.getByTestId("dev-check-key").click();
    await expect(dev.getByTestId("dev-key-status")).toHaveText("valid");
    await page.keyboard.press("Escape");
    // /dev off hides it again; bare /dev then says how to turn it on
    await send(page, "/dev off");
    await expect(page.getByTestId("open-dev")).toHaveCount(0);
    await send(page, "/dev");
    await expect(page.getByTestId("composer-error")).toContainText("/dev on");
    await send(page, "/dev on");
    await send(page, "/dev");
    await expect(page.getByTestId("dev-dialog")).toBeVisible();
  });

  test("dev mode: the Dev panel shows a member with two devices as two rows", async ({ page }) => {
    await open(page);
    type Mock = { __rainshadowMock: { useDeviceLink(name: string): unknown } };
    await page.evaluate(() => (globalThis as unknown as Mock).__rainshadowMock.useDeviceLink("amber-heron"));
    await send(page, "/dev on");
    await send(page, "/dev");
    const dev = page.getByTestId("dev-dialog");
    await expect(dev.getByTestId("dev-generation")).toHaveText("0");
    const mine = dev.getByTestId("dev-members").locator("td.me");
    await expect(mine).toHaveCount(2);
  });

  test("network kick from the nick list: confirm, rotate, cascade", async ({ page }) => {
    await open(page);
    await send(page, "/dev on");
    await page.keyboard.press("ControlOrMeta+Shift+L");
    await page.getByTestId("nick-scarlet").click();
    await page.getByTestId("network-kick-scarlet").click();
    const confirm = page.getByTestId("network-kick-confirm");
    await expect(confirm).toContainText("Remove scarlet from the whole network jpod?");
    await confirm.getByRole("textbox", { name: "Removal reason" }).fill("bye");
    await page.getByTestId("network-kick-go").click();
    await expect(page.getByTestId("nick-scarlet")).toHaveCount(0);
    await page.keyboard.press("Escape");
    await page.getByTestId("open-dev").click();
    await expect(page.getByTestId("dev-generation")).toHaveText("1");
    await expect(page.getByTestId("dev-members")).not.toContainText("scarlet");
  });

  test("kick asks for confirmation and an optional reason", async ({ page }) => {
    await open(page);
    await page.keyboard.press("ControlOrMeta+Shift+L");
    await page.getByTestId("nick-granny").click();
    await page.getByTestId("kick-granny").click();
    const confirm = page.getByTestId("kick-confirm");
    await expect(confirm).toContainText("Everyone in it sees who removed them");
    await confirm.getByRole("textbox", { name: "Kick reason" }).fill("flapping");
    await page.getByTestId("kick-go").click();
    await expect(page.getByTestId("messages")).toContainText("removed granny") // a seam (C16);
    await expect(page.getByTestId("messages")).toContainText("removed granny: flapping");
  });

  test("locked data dir: use a different data dir instead of waiting", async ({ page }) => {
    await page.goto("/?fresh&locked");
    const screen = page.getByTestId("startup-error");
    await expect(screen).toContainText("TUI");
    await page.getByTestId("other-data-dir").click();
    await page.getByTestId("other-data-dir-path").fill("relative/path");
    await screen.getByRole("button", { name: "Open" }).click();
    await expect(screen).toContainText("full path");
    await page.getByTestId("other-data-dir-path").fill("~/rainshadow-gui");
    await screen.getByRole("button", { name: "Open" }).click();
    await expect(page.getByTestId("shell")).toBeVisible();
  });

  test("settings: notification detail defaults to name only", async ({ page }) => {
    await open(page);
    await page.getByTestId("open-settings").click();
    const detail = page.getByTestId("notification-detail");
    await expect(detail.getByRole("radio", { name: /Name only/ })).toBeChecked();
    await detail.getByRole("radio", { name: /Nothing/ }).check();
    await expect(detail.getByRole("radio", { name: /Nothing/ })).toBeChecked();
  });

  test("log layout: dragging the grip after the nicks resizes the nick column", async ({ page }) => {
    await open(page);
    const nickCol = () => page.evaluate(() => document.documentElement.style.getPropertyValue("--nick-col"));
    // No grip in Letter (no nick column); Settings → Log puts one on the pane.
    await expect(page.getByTestId("nick-grip")).toHaveCount(0);
    await page.getByTestId("open-settings").click();
    await page.getByTestId("density-log").click();
    await page.keyboard.press("Escape");
    const grip = page.getByTestId("nick-grip");
    await expect(grip).toHaveAttribute("aria-valuenow", "10");
    // Far right: clamps at the widest column, live and then saved.
    const box = (await grip.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + 600, box.y + box.height / 2, { steps: 6 });
    await expect.poll(nickCol).toBe("24ch");
    await page.mouse.up();
    await expect(grip).toHaveAttribute("aria-valuenow", "24");
    // Keyboard: one character per arrow; double-click goes back to the default.
    await grip.focus();
    await page.keyboard.press("ArrowLeft");
    await expect(grip).toHaveAttribute("aria-valuenow", "23");
    await expect.poll(nickCol).toBe("23ch");
    await grip.dblclick();
    await expect(grip).toHaveAttribute("aria-valuenow", "10");
    await expect.poll(nickCol).toBe("10ch");
    // The grip follows the column: it moved left with it.
    const after = (await grip.boundingBox())!;
    expect(after.x).toBeLessThan(box.x + 600);
    await page.mouse.move(after.x + after.width / 2, after.y + after.height / 2);
    await page.mouse.down();
    await page.mouse.move(Math.max(0, after.x - 600), after.y + after.height / 2, { steps: 6 });
    await page.mouse.up();
    await expect(grip).toHaveAttribute("aria-valuenow", "6");
    await expect.poll(nickCol).toBe("6ch");
  });

  test("the sidebar and thread dividers drag, step from the keyboard and reset", async ({ page }) => {
    await open(page);
    const cssVar = (name: string) => page.evaluate((n) => document.documentElement.style.getPropertyValue(n), name);
    const sidebar = page.getByTestId("splitter-sidebar_width");
    await expect(sidebar).toHaveAttribute("aria-valuenow", "248");
    // The divider takes no room: its hit area sits over the sidebar's border.
    const box = (await sidebar.boundingBox())!;
    const y = box.y + box.height / 2;
    const mid = (b: { x: number; width: number }) => b.x + b.width / 2;
    await page.mouse.move(mid(box), y);
    await page.mouse.down();
    await page.mouse.move(mid(box) + 60, y, { steps: 4 });
    await expect.poll(() => cssVar("--sidebar-w")).toBe("308px"); // live
    await page.mouse.up();
    await expect(sidebar).toHaveAttribute("aria-valuenow", "308"); // saved
    await expect(page.getByTestId("shell").locator("> .sidebar")).toHaveCSS("width", "308px");
    // Far right clamps at the widest sidebar; the keyboard steps 16px; double-click resets.
    const b2 = (await sidebar.boundingBox())!;
    await page.mouse.move(mid(b2), y);
    await page.mouse.down();
    await page.mouse.move(mid(b2) + 900, y, { steps: 4 });
    await page.mouse.up();
    await expect(sidebar).toHaveAttribute("aria-valuenow", "480");
    await sidebar.focus();
    await page.keyboard.press("ArrowLeft");
    await expect(sidebar).toHaveAttribute("aria-valuenow", "464");
    await expect.poll(() => cssVar("--sidebar-w")).toBe("464px");
    await sidebar.dblclick();
    await expect(sidebar).toHaveAttribute("aria-valuenow", "248");
    // The thread column has one too, and grows as its divider moves left.
    await expect(page.getByTestId("splitter-thread_width")).toHaveCount(0);
    await page.getByTestId("messages").getByTestId("thread-link").first().click();
    const thread = page.getByTestId("splitter-thread_width");
    await expect(thread).toHaveAttribute("aria-valuenow", "468");
    const t = (await thread.boundingBox())!;
    await page.mouse.move(mid(t), t.y + t.height / 2);
    await page.mouse.down();
    await page.mouse.move(mid(t) - 100, t.y + t.height / 2, { steps: 4 });
    await page.mouse.up();
    await expect(thread).toHaveAttribute("aria-valuenow", "568");
    await expect(page.getByTestId("right-column")).toHaveCSS("width", "568px");
    await thread.focus();
    await page.keyboard.press("ArrowRight"); // the divider moves right: the column narrows
    await expect(thread).toHaveAttribute("aria-valuenow", "552");
    await thread.dblclick();
    await expect(thread).toHaveAttribute("aria-valuenow", "468");
    // With the thread open, the sidebar stops where the conversation would get too narrow.
    const b3 = (await sidebar.boundingBox())!;
    await page.mouse.move(mid(b3), y);
    await page.mouse.down();
    await page.mouse.move(mid(b3) + 900, y, { steps: 4 });
    await page.mouse.up();
    await expect(sidebar).toHaveAttribute("aria-valuenow", "452"); // 1280 - 468 - 360
  });

  test("composer: :name suggests emoji, ⇥ inserts, a finished :name: becomes the emoji", async ({ page }) => {
    await open(page);
    const c = composer(page);
    const list = page.getByTestId("emoji-ac");
    await c.pressSequentially("hello :c");
    await expect(list).toHaveCount(0); // one character is not a query yet
    await c.pressSequentially("a");
    await expect(list).toBeVisible();
    const options = list.getByRole("option");
    await expect(options.first()).toContainText(":cat:");
    await expect(options.first()).toHaveAttribute("aria-selected", "true");
    await expect(c).toHaveAttribute("aria-expanded", "true");
    await c.press("ArrowDown");
    await expect(options.nth(1)).toHaveAttribute("aria-selected", "true");
    await c.press("ArrowUp");
    await c.press("Tab");
    await expect(c).toHaveValue("hello 🐱 ");
    await expect(list).toHaveCount(0);
    await expect(c).toBeFocused();
    // the closing colon of a known name replaces it as you type; a time is left alone
    await c.pressSequentially("and :tada: at 10:30:");
    await expect(c).toHaveValue("hello 🐱 and 🎉 at 10:30:");
    // ↩ on the list inserts rather than sending; Esc keeps what was typed and types on
    await c.pressSequentially(" :fire");
    await expect(options.first()).toContainText(":fire:");
    await c.press("Enter");
    await expect(c).toHaveValue("hello 🐱 and 🎉 at 10:30: 🔥 ");
    await expect(lines(page).filter({ hasText: "hello 🐱" })).toHaveCount(0);
    await c.pressSequentially(":he");
    await expect(list).toBeVisible();
    await c.press("Escape");
    await expect(list).toHaveCount(0);
    await expect(c).toHaveValue("hello 🐱 and 🎉 at 10:30: 🔥 :he");
    await c.pressSequentially("a");
    await expect(list).toHaveCount(0); // the dismissed query stays dismissed while it grows
    await c.press("Enter");
    await expect(lines(page).filter({ hasText: "hello 🐱 and 🎉 at 10:30: 🔥 :hea" })).toHaveCount(1);
  });

  test("thread replies stay out of the channel by default; the root opens the panel", async ({ page }) => {
    await open(page);
    const msgs = page.getByTestId("messages");
    await expect(msgs).toContainText("has anyone seen a stale join slot");
    await expect(msgs).not.toContainText("the server says: 409");
    await expect(msgs.locator(".quote")).toHaveCount(0);
    await msgs.getByTestId("thread-link").first().click();
    await expect(page.getByTestId("thread-panel")).toContainText("the server says: 409");
  });

  test("a reply to a closed thread marks it new; opening the thread clears it", async ({ page }) => {
    await open(page);
    await composer(page).fill("does anyone want a thread?");
    await composer(page).press("Enter");
    const root = lines(page).filter({ hasText: "does anyone want a thread?" });
    await expect(root.getByTestId("thread-new")).toBeVisible({ timeout: 10_000 });
    // The bot's reply is in the thread, not the channel: the channel has just the root.
    await expect(lines(page).filter({ hasText: "does anyone want a thread?" })).toHaveCount(1);
    await root.getByTestId("thread-link").click();
    await expect(page.getByTestId("thread-panel").getByTestId("line")).toHaveCount(1, { timeout: 5_000 });
    await expect(root.getByTestId("thread-new")).toHaveCount(0);
  });

  test("consecutive replies to one message show the quote once", async ({ page }) => {
    await open(page);
    await page.getByTestId("open-settings").click();
    await page.getByTestId("set-threads-inline").check();
    await page.keyboard.press("Escape");
    // In the mock's #general, ruffles and granny both reply to blackberry's question in a row.
    const quotes = page.getByTestId("messages").locator(".quote");
    await expect(page.getByTestId("messages")).toContainText("the server says: 409");
    const n = await quotes.count();
    const marks = await page.getByTestId("messages").locator(".reply-mark").count();
    expect(marks).toBeGreaterThan(0);
    expect(n).toBeLessThan(n + marks);
  });

  // A 1×1 PNG.
  const PNG = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
    "base64",
  );

  test("share files: pick, caption, inline image, save and show in Finder @webkit", async ({ page }) => {
    await open(page);
    await page.getByTestId("file-input").setInputFiles([
      { name: "orca.png", mimeType: "image/png", buffer: PNG },
      { name: "field notes.txt", mimeType: "text/plain", buffer: Buffer.from("click click") },
    ]);
    const staged = page.getByTestId("staged-files");
    await expect(staged).toContainText("orca.png");
    await expect(staged).toContainText("field notes.txt");
    await send(page, "two things from the shallows");
    await expect(staged).toHaveCount(0);

    const img = lines(page).filter({ hasText: "two things from the shallows" });
    await expect(img.getByTestId("file-image").locator("img")).toBeVisible();
    expect(await img.locator("img").evaluate((el: HTMLImageElement) => el.naturalWidth)).toBe(1);
    // The second file has no caption and no preview: a card.
    const doc = lines(page).filter({ hasText: "field notes.txt" });
    await expect(doc.getByTestId("file-image")).toHaveCount(0);
    await doc.getByTestId("file-save").click();
    await expect(page.getByTestId("toast").filter({ hasText: "saved to" })).toContainText("field notes.txt");
    await expect(doc.getByTestId("file-reveal")).toBeVisible();

    // Full size on click; Esc closes.
    await img.getByTestId("file-image").click();
    await expect(page.getByRole("dialog", { name: "orca.png" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog", { name: "orca.png" })).toHaveCount(0);
  });

  test("drop a file anywhere to stage it; /attach opens the picker", async ({ page }) => {
    await open(page);
    await page.evaluate(() => {
      const dt = new DataTransfer();
      dt.items.add(new File(["hello"], "dropped.txt", { type: "text/plain" }));
      window.dispatchEvent(new DragEvent("dragenter", { dataTransfer: dt, cancelable: true }));
    });
    await expect(page.getByTestId("drop-overlay")).toContainText("Drop to share here");
    await page.evaluate(() => {
      const dt = new DataTransfer();
      dt.items.add(new File(["hello"], "dropped.txt", { type: "text/plain" }));
      window.dispatchEvent(new DragEvent("drop", { dataTransfer: dt, cancelable: true }));
    });
    await expect(page.getByTestId("drop-overlay")).toHaveCount(0);
    await expect(page.getByTestId("staged-files")).toContainText("dropped.txt");
    await composer(page).press("Enter");
    await expect(lines(page).filter({ hasText: "dropped.txt" })).toHaveCount(1);

    const chooser = page.waitForEvent("filechooser");
    await send(page, "/attach ~/anything.png");
    await chooser;
  });
});
